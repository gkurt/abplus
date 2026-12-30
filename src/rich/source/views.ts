// How some parts of the document show: pictures, code with its language, and the boxes of tasks.
import type { Node } from 'prosemirror-model';
import type { EditorView, NodeView } from 'prosemirror-view';

import { send } from './app';
import { showCard } from './card';
import { fits } from './schema';

type Place = () => number | undefined;

/** Pictures come from the app, which looks for them beside the file. */
const pictures = new Map<string, { url?: string; why?: string; waiting: (() => void)[] }>();
const asked: string[] = [];

export function pictureArrived(n: number, url: string | null, why: string): void {
  const picture = pictures.get(asked[n]);
  if (!picture) return;
  if (url) picture.url = url;
  else picture.why = why;
  picture.waiting.splice(0).forEach((f) => f());
}

const near = new IntersectionObserver(
  (all) => {
    for (const one of all) {
      if (!one.isIntersecting) continue;
      near.unobserve(one.target);
      (one.target as HTMLElement & { ask?: () => void }).ask?.();
    }
  },
  { rootMargin: '800px' },
);

class ImageView implements NodeView {
  dom = document.createElement('span');

  constructor(
    private node: Node,
    private view: EditorView,
    private place: Place,
  ) {
    this.dom.className = 'image';
    this.show();
    this.dom.ondblclick = () => editImage(view, place());
  }

  private show(): void {
    const { src, alt, title } = this.node.attrs;
    this.dom.title = title || src;
    const known = pictures.get(src);
    if (known?.url) {
      const img = document.createElement('img');
      Object.assign(img, { src: known.url, alt, draggable: false });
      img.onerror = () => this.missing('This picture can’t be shown');
      this.dom.replaceChildren(img);
      return;
    }
    const web = /^(https?:)?\/\//i.test(src);
    this.missing(known?.why ?? (web ? 'Pictures from the web are not loaded' : ''));
    if (known?.why || web) return;
    Object.assign(this.dom, {
      ask: () => {
        let picture = pictures.get(src);
        if (!picture) {
          picture = { waiting: [] };
          pictures.set(src, picture);
          asked.push(src);
          send(`picture/${asked.length - 1}`, src);
        }
        if (picture.url || picture.why) return this.show();
        picture.waiting.push(() => this.node.attrs.src === src && this.show());
      },
    });
    near.observe(this.dom);
  }

  private missing(why: string): void {
    const box = document.createElement('span');
    box.className = 'missing';
    box.textContent = this.node.attrs.alt || this.node.attrs.src;
    if (why) box.title = `${why}: ${this.node.attrs.src}`;
    this.dom.replaceChildren(box);
  }

  update(node: Node): boolean {
    if (node.type !== this.node.type) return false;
    const same = node.sameMarkup(this.node);
    this.node = node;
    if (!same) this.show();
    return true;
  }

  selectNode = () => this.dom.classList.add('chosen');
  deselectNode = () => this.dom.classList.remove('chosen');
  destroy = () => near.unobserve(this.dom);
}

export function editImage(view: EditorView, pos: number | undefined): void {
  const node = pos === undefined ? null : view.state.doc.nodeAt(pos);
  if (pos === undefined || node?.type.name !== 'image') return;
  const rect = (view.nodeDOM(pos) as HTMLElement).getBoundingClientRect();
  showCard(
    view,
    rect,
    [
      { name: 'src', label: 'File or address', value: node.attrs.src },
      { name: 'alt', label: 'Description', value: node.attrs.alt },
      { name: 'title', label: 'Title', value: node.attrs.title },
    ],
    [{ label: 'Apply', run: (now) => fits(now.src) && view.state.doc.nodeAt(pos) === node && view.dispatch(view.state.tr.setNodeMarkup(pos, null, now)) }],
  );
}

class RawView implements NodeView {
  dom = document.createElement('span');

  constructor(node: Node, view: EditorView, place: Place) {
    this.dom.className = 'raw';
    this.dom.textContent = node.attrs.text;
    this.dom.title = 'Double-click to edit the source';
    this.dom.ondblclick = () => editRaw(view, place());
  }
}

export function editRaw(view: EditorView, pos: number | undefined): void {
  const node = pos === undefined ? null : view.state.doc.nodeAt(pos);
  if (pos === undefined || node?.type.name !== 'raw') return;
  const rect = (view.nodeDOM(pos) as HTMLElement).getBoundingClientRect();
  const apply = (now: Record<string, string>) => {
    if (view.state.doc.nodeAt(pos) !== node) return;
    view.dispatch(now.text ? view.state.tr.setNodeMarkup(pos, null, now) : view.state.tr.delete(pos, pos + 1));
  };
  showCard(view, rect, [{ name: 'text', label: 'Source', value: node.attrs.text, long: node.attrs.text.includes('\n') }], [{ label: 'Apply', run: apply }]);
}

class CodeView implements NodeView {
  dom = document.createElement('div');
  contentDOM = document.createElement('code');
  private button = document.createElement('button');

  constructor(
    private node: Node,
    view: EditorView,
    place: Place,
  ) {
    this.dom.className = 'codebox';
    this.contentDOM.spellcheck = false;
    const pre = document.createElement('pre');
    pre.append(this.contentDOM);
    this.button.type = 'button';
    this.button.contentEditable = 'false';
    this.button.tabIndex = -1;
    this.button.onmousedown = (event) => event.preventDefault();
    this.button.onclick = () => {
      const apply = ({ info }: Record<string, string>) => {
        const pos = place();
        if (pos !== undefined) view.dispatch(view.state.tr.setNodeMarkup(pos, null, { ...this.node.attrs, info: info.trim() }));
      };
      showCard(view, this.button.getBoundingClientRect(), [{ name: 'info', label: 'Language', value: this.node.attrs.info, hint: 'rust' }], [{ label: 'Apply', run: apply }]);
    };
    this.dom.append(this.button, pre);
    this.name();
  }

  private name(): void {
    this.button.textContent = this.node.attrs.info || 'Language';
    this.button.classList.toggle('none', !this.node.attrs.info);
  }

  update(node: Node): boolean {
    if (node.type !== this.node.type) return false;
    this.node = node;
    this.name();
    return true;
  }

  stopEvent = (event: Event) => this.button.contains(event.target as globalThis.Node);
  ignoreMutation = (change: { target: globalThis.Node }) => !this.contentDOM.contains(change.target);
}

class ItemView implements NodeView {
  dom = document.createElement('li');
  contentDOM = document.createElement('div');
  private box: HTMLInputElement | null = null;

  constructor(
    private node: Node,
    view: EditorView,
    place: Place,
  ) {
    this.dom.append(this.contentDOM);
    if (node.attrs.checked === null) return;
    this.dom.className = 'task';
    this.box = document.createElement('input');
    Object.assign(this.box, { type: 'checkbox', checked: node.attrs.checked, tabIndex: -1 });
    this.box.contentEditable = 'false';
    this.box.onmousedown = (event) => event.preventDefault();
    this.box.onclick = (event) => {
      event.preventDefault();
      const pos = place();
      if (pos !== undefined) view.dispatch(view.state.tr.setNodeMarkup(pos, null, { ...this.node.attrs, checked: !this.node.attrs.checked }));
    };
    this.dom.prepend(this.box);
  }

  update(node: Node): boolean {
    if (node.type !== this.node.type || (node.attrs.checked === null) !== !this.box) return false;
    this.node = node;
    // After the click, which would set it back.
    const box = this.box;
    if (box) setTimeout(() => (box.checked = this.node.attrs.checked));
    return true;
  }

  stopEvent = (event: Event) => event.target === this.box;
  ignoreMutation = (change: { target: globalThis.Node }) => !this.contentDOM.contains(change.target) && change.target !== this.contentDOM;
}

class TableView implements NodeView {
  dom = document.createElement('div');
  contentDOM = document.createElement('tbody');

  constructor(private node: Node) {
    this.dom.className = 'wide';
    const table = document.createElement('table');
    table.append(this.contentDOM);
    this.dom.append(table);
  }

  update(node: Node): boolean {
    if (node.type !== this.node.type) return false;
    this.node = node;
    return true;
  }

  ignoreMutation = (change: { type: string; target: globalThis.Node }) => change.type !== 'selection' && !this.contentDOM.contains(change.target);
}

export const nodeViews = {
  image: (node: Node, view: EditorView, place: Place) => new ImageView(node, view, place),
  raw: (node: Node, view: EditorView, place: Place) => new RawView(node, view, place),
  code: (node: Node, view: EditorView, place: Place) => new CodeView(node, view, place),
  item: (node: Node, view: EditorView, place: Place) => new ItemView(node, view, place),
  table: (node: Node) => new TableView(node),
};

