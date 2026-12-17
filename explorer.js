import { initialState, rows, selection, size, step } from './sample.js';

const demo = document.querySelector('#demo');
const list = demo.querySelector('#rows');
const details = demo.querySelector('#details');
const controls = demo.querySelector('.controls');
const back = controls.querySelector('[data-action=back]');
const reset = demo.querySelector('[data-action=reset]');
const markLabel = controls.querySelector('[data-action=mark] span');
const example = document.querySelector('[data-example=explore]');
const status = demo.querySelector('.status');
let state = initialState();

list.removeAttribute('aria-disabled');
list.setAttribute('aria-describedby', 'path instructions');
list.setAttribute('aria-activedescendant', 'row-' + state.cursor);
list.tabIndex = 0;
controls.hidden = false;
reset.hidden = false;
demo.querySelector('.interactive').hidden = false;
example.hidden = false;

function render() {
  const { directory, cursor, trail, marks } = state;
  const entry = directory.children[cursor];
  const path = [...trail.map(frame => frame.directory), directory]
    .map(node => node.name.replace(/\/$/, '')).join('/');
  demo.querySelector('#path').textContent = path;
  demo.querySelector('#view').textContent = state.details ? 'Details' : 'Explorer';
  list.hidden = state.details;
  details.hidden = !state.details;
  controls.querySelector('.move').hidden = state.details;
  controls.querySelector('.move span').hidden = trail.length > 0;
  markLabel.textContent = marks.has(entry) ? 'unmark' : 'mark';
  back.hidden = !state.details && trail.length === 0;
  back.innerHTML = state.details ? '<kbd>Esc</kbd> back' : '<kbd>←</kbd> up';
  for (const child of controls.querySelectorAll('button:not([data-action=back])')) {
    child.hidden = state.details;
  }

  if (state.details) {
    details.querySelector('#detail-name').textContent = entry.name;
    details.querySelector('#detail-size').textContent = 'Allocated · ' + size(entry)
      + (entry.incomplete ? ' · Incomplete' : '');
    details.querySelector('#detail-label').textContent = entry.label ? 'Recognized · ' + entry.label : '';
    details.querySelector('#detail-text').textContent = entry.description;
  } else {
    list.innerHTML = rows(state);
    list.setAttribute('aria-activedescendant', 'row-' + cursor);
  }

  const total = selection(marks);
  const summary = marks.size
    ? marks.size + ' marked · ' + size(total) + ' allocated' + (total.nested ? ' · ' + total.nested + ' nested' : '')
    : '';
  if (status.textContent !== summary) status.textContent = summary;
}

function update(next) {
  state = next;
  render();
  (state.details ? details : list).focus({ preventScroll: true });
  // A zoomed viewport can show only part of the listbox.
  const active = state.details ? details : list.querySelector('.current');
  active.scrollIntoView({ block: 'nearest' });
}

const shortcuts = {
  ArrowUp: 'previous', ArrowDown: 'next', Enter: 'open',
  ArrowLeft: 'back', Escape: 'back', i: 'details', ' ': 'mark',
};

demo.addEventListener('keydown', event => {
  if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
  const action = shortcuts[event.key];
  if (!action || (state.details && !['details', 'back'].includes(action))) return;
  // Keep native Enter/Space activation and the normal Tab order for buttons.
  if (event.target.closest('button') && ['Enter', ' '].includes(event.key)) return;
  event.preventDefault();
  if (!event.repeat || action === 'next' || action === 'previous') update(step(state, action));
});

demo.addEventListener('click', event => {
  const button = event.target.closest('[data-action]');
  if (button) return update(step(state, button.dataset.action));
  const row = event.target.closest('[data-index]');
  if (!row) return;
  const index = Number(row.dataset.index);
  update(index === state.cursor ? step(state, 'open') : { ...state, cursor: index });
});

example.addEventListener('click', () => {
  update({ ...initialState(), cursor: 0, marks: state.marks });
});
