import assert from 'node:assert/strict';
import test from 'node:test';
import { initialState, markFor, project, selection, size, step } from '../sample.js';
import { basePath } from '../scripts/build.mjs';

const [target, modules, cache] = project.children;
const [debug, release] = target.children;

test('ordered fixture has consistent subtree allocations and coverage', () => {
  assert.deepEqual(project.children.map(size),
    ['8.0 GB', '4.6 GB', '≥ 2.6 GB', '1.6 GB', '900 MB', '550 MB']);
  function check(folder) {
    const { children, bytes } = folder;
    assert.equal(bytes, children.reduce((total, child) => total + (child.bytes ?? 0), 0));
    assert.equal(folder.incomplete, children.some(child => child.incomplete));
    assert.deepEqual(children, children.toSorted((a, b) => b.bytes - a.bytes));
    for (const child of children) if (child.children) check(child);
  }
  check(project);
});

test('count the outermost marks, retaining descendants on unmark', () => {
  const marks = new Set([debug, release, modules, target, debug.children[0]]);
  assert.deepEqual(selection(marks), { bytes: 12_600_000_000, incomplete: false, nested: 3 });
  marks.delete(target);
  assert.deepEqual(selection(marks), { bytes: 12_600_000_000, incomplete: false, nested: 1 });
  marks.delete(debug);
  assert.deepEqual(selection(marks), { bytes: 10_200_000_000, incomplete: false, nested: 0 });
  assert.equal(markFor(target, { ...initialState(), marks }), '-');
});

test('known lower bounds propagate and an unreadable entry never looks empty', () => {
  const denied = cache.children.at(-1);
  assert.equal(size(denied), 'Unknown');
  assert.equal(size(selection(new Set([denied]))), 'Unknown');
  assert.equal(size(selection(new Set([denied, target]))), '≥ 8.0 GB');
  assert.equal(size(selection(new Set([cache, target, denied]))), '≥ 10.6 GB');
  assert.equal(size(selection(new Set([cache.children[0]]))), '1.8 GB');
  const dist = project.children.at(-1);
  const partial = selection(new Set([target, cache, dist]));
  assert.equal(partial.bytes, 11_150_000_000);
  assert.equal(size(partial), '≥ 11.1 GB');
});

test('navigation and marking keep separate state', () => {
  const initial = initialState();
  const perform = (...actions) => actions.reduce(step, initial);
  assert.equal(perform('previous', 'previous').cursor, 0);
  const inside = perform('previous', 'mark', 'previous', 'open');
  assert.equal(inside.directory, target);
  assert.equal(inside.cursor, 0);
  assert.equal(markFor(debug, inside), '+');
  const marked = step(inside, 'mark');
  assert.equal(markFor(debug, marked), '*');
  assert.equal(marked.cursor, 1);
  assert.equal(step(marked, 'back').cursor, 0);
  assert.equal(initial.marks.size, 0);
  assert.deepEqual(step(marked, 'reset'), initial);
});

test('base path is absolute and safe to insert into static links', () => {
  assert.equal(basePath(), '/sweep/');
  assert.equal(basePath('/'), '/');
  assert.equal(basePath('/a-b/c/'), '/a-b/c/');
  for (const value of ['..', '/../../', '//other/', '/sweep', '/"attr/']) {
    assert.throws(() => basePath(value), /BASE_PATH/);
  }
});
