// The small card for an address, the name of a language and the source of a formula.
import type { EditorView } from 'prosemirror-view';

export interface Field {
  name: string;
  label: string;
  value: string;
  hint?: string;
  long?: boolean;
}

interface Action {
  label: string;
  run(values: Record<string, string>): void;
}

let open: HTMLElement | null = null;

export function closeCard(): boolean {
  const was = !!open;
  open?.remove();
  open = null;
  return was;
}

/** Shows the card under `rect`. Return and the first action do the same, and Escape does nothing. */
export function showCard(view: EditorView, rect: { left: number; bottom: number }, fields: Field[], actions: Action[]): void {
  closeCard();
  const card = document.createElement('form');
  card.className = 'card';
  const inputs = fields.map((field) => {
    const label = document.createElement('label');
    label.append(field.label);
    const input = document.createElement(field.long ? 'textarea' : 'input');
    Object.assign(input, { value: field.value, placeholder: field.hint ?? '', spellcheck: false, autocapitalize: 'off' });
    input.setAttribute('autocorrect', 'off');
    label.append(input);
    card.append(label);
    return input;
  });
  const values = () => Object.fromEntries(fields.map((field, i) => [field.name, inputs[i].value]));
  const done = (action: Action) => {
    const said = values();
    closeCard();
    view.focus();
    action.run(said);
  };
  const row = document.createElement('div');
  row.className = 'actions';
  actions.forEach((action, i) => {
    const button = document.createElement('button');
    button.type = 'button';
    button.textContent = action.label;
    if (i === 0) button.className = 'main';
    button.onclick = () => done(action);
    row.append(button);
  });
  card.append(row);
  card.onsubmit = (event) => event.preventDefault();
  card.onkeydown = (event) => {
    event.stopPropagation();
    if (event.key === 'Escape') {
      event.preventDefault();
      closeCard();
      view.focus();
    } else if (event.key === 'Enter' && !event.isComposing && !(event.target instanceof HTMLButtonElement) && !(event.shiftKey && event.target instanceof HTMLTextAreaElement)) {
      event.preventDefault();
      done(actions[0]);
    }
  };
  document.body.append(card);
  open = card;
  const width = card.offsetWidth;
  const left = Math.max(8, Math.min(rect.left, document.documentElement.clientWidth - width - 8));
  const below = rect.bottom + 6 + card.offsetHeight < window.innerHeight;
  card.style.left = `${left + window.scrollX}px`;
  card.style.top = `${(below ? rect.bottom + 6 : Math.max(8, rect.bottom - card.offsetHeight - 30)) + window.scrollY}px`;
  inputs[0].focus();
  inputs[0].select();
}

document.addEventListener('mousedown', (event) => {
  if (open && !open.contains(event.target as globalThis.Node)) closeCard();
});
