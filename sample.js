// A small, fixed excerpt of one simulated scan. Decimal units match Sweep's UI.
function file(name, mb, description) {
  return { name, bytes: Math.round(mb * 1_000_000), description };
}

function folder(name, children, description, label) {
  return {
    name: name.startsWith('~') ? name : name + '/',
    children,
    description,
    label,
    bytes: children.reduce((sum, child) => sum + (child.bytes ?? 0), 0),
    incomplete: children.some(child => child.incomplete),
  };
}

export const project = folder('~/Developer/demo', [
  folder('target', [
    folder('debug', [
      file('libdemo.rlib', 3200, 'The compiled library from a debug build.'),
      file('demo', 1800, 'The debug executable includes symbols for the debugger.'),
      file('libdemo.a', 600, 'A static library produced by the build.'),
    ], 'Unoptimized builds account for most of this project’s Rust output.'),
    folder('release', [
      file('libdemo.rlib', 1500, 'Optimized library output.'),
      file('demo', 900, 'The optimized release executable.'),
    ], 'Output from the release profile.'),
    file('CACHEDIR.TAG', 0, 'A marker file inside the target directory.'),
  ], 'Sweep found Cargo.toml beside target/ and a CACHEDIR.TAG file inside it.',
  'Rust build output'),
  folder('node_modules', [
    folder('@tools', [
      file('compiler.wasm', 1800, 'The toolchain’s compiled WebAssembly module.'),
      file('types.d.ts', 53, 'Type definitions shipped with the compiler.'),
    ], 'Packages installed under the @tools scope.'),
    folder('bundler', [
      file('native.node', 1200, 'The bundler’s native extension.'),
      file('index.js', 246, 'JavaScript distributed with the bundler.'),
    ], 'A build dependency installed for this project.'),
    folder('renderer', [
      file('engine.wasm', 1100, 'A rendering engine bundled with the package.'),
      file('index.js', 200, 'The renderer’s JavaScript entry point.'),
    ], 'The renderer used to generate previews.'),
    file('.package-lock.json', 1, 'A lockfile inside the dependency directory.'),
  ], 'Sweep found package.json beside node_modules/ and a .package-lock.json file inside it.',
  'Installed Node.js dependencies'),
  folder('.cache', [
    folder('bundler', [
      file('chunks.pack', 1410, 'Cached module chunks.'),
      file('index.pack', 390, 'The bundler’s index of compiled modules.'),
    ], 'Cached modules and their index.'),
    file('previews.db', 800, 'An index of rendered project previews.'),
    { name: 'private/', bytes: null, incomplete: true,
      description: 'Permission denied. Sweep could not measure this directory. Its size is unknown.' },
  ], 'Sweep could not read private/. The measured files add up to at least 2.6 GB.'),
  folder('build', [
    file('app.bundle', 1050, 'The bundled application.'),
    file('app.map', 550, 'Source mappings used when debugging the bundle.'),
  ], 'These files share a build directory. Its name alone does not identify the tool.'),
  folder('artifacts', [
    file('demo.zip', 650, 'A packaged copy of the sample application.'),
    file('report.html', 250, 'A test report with embedded images.'),
  ], 'An archive and a test report from the sample project.'),
  folder('dist', [
    file('main.js', 325, 'The bundled application script.'),
    file('assets.zip', 225, 'An archive of static assets.'),
  ], 'The sample project’s distribution files.'),
]);

export function size({ bytes, incomplete }) {
  if (bytes === null) return 'Unknown';
  // Rounding a lower bound up could claim more than we actually observed.
  const gb = incomplete ? Math.floor(bytes / 1e8) / 10 : bytes / 1e9;
  const value = bytes >= 1e9 ? gb.toFixed(1) + ' GB'
    : bytes === 0 ? '0 B' : bytes / 1e6 + ' MB';
  return (incomplete ? '≥ ' : '') + value;
}

export function initialState() {
  return { directory: project, cursor: 1, trail: [], marks: new Set(), details: false };
}

// Explicit marks survive changes to enclosing marks. Traverse only as far as
// each outermost mark so a directory always contributes its allocation once.
export function selection(marks) {
  let bytes = 0;
  let incomplete = false;
  let roots = 0;
  function count(entry) {
    if (marks.has(entry)) {
      roots++;
      if (entry.bytes !== null) bytes += entry.bytes;
      if (entry.incomplete) incomplete = true;
    } else {
      entry.children?.forEach(count);
    }
  }
  count(project);
  if (incomplete && bytes === 0) bytes = null;
  return { bytes, incomplete, nested: marks.size - roots };
}

export function markFor(entry, state) {
  const { directory, marks, trail } = state;
  if (marks.has(entry)) return '*';
  if (marks.has(directory) || trail.some(frame => marks.has(frame.directory))) return '+';
  const containsMark = node => marks.has(node) || node.children?.some(containsMark);
  return containsMark(entry) ? '-' : '';
}

export function step(state, action) {
  const { directory, cursor, trail, marks, details } = state;
  const entry = directory.children[cursor];
  if (action === 'reset') return initialState();
  if (action === 'details') return { ...state, details: !details };
  if (details) {
    return action === 'back' ? { ...state, details: false } : state;
  }

  const next = Math.min(directory.children.length - 1, cursor + 1);
  switch (action) {
    case 'previous': return { ...state, cursor: Math.max(0, cursor - 1) };
    case 'next': return { ...state, cursor: next };
    case 'mark': {
      const changed = new Set(marks);
      if (marks.has(entry)) changed.delete(entry);
      else changed.add(entry);
      return { ...state, marks: changed, cursor: next };
    }
    case 'open':
      if (!entry.children) return { ...state, details: true };
      return { ...state, directory: entry, cursor: 0, trail: [...trail, { directory, cursor }] };
    case 'back':
      if (!trail.length) return state;
      return { ...state, ...trail.at(-1), trail: trail.slice(0, -1) };
    default: return state;
  }
}

// Render the fixed sample after interaction. Tests compare the initial rows with index.html.
export function rows(state) {
  const entries = state.directory.children;
  const max = Math.max(...entries.map(entry => entry.bytes ?? 0));
  return entries.map((entry, index) => {
    const mark = markFor(entry, state);
    const hint = { '*': 'Marked', '+': 'Included in marked folder', '-': 'Contains marks' }[mark];
    const note = [entry.incomplete && 'Incomplete', hint].filter(Boolean).join(', ');
    const width = entry.bytes === null || !max ? 0 : (entry.bytes / max * 100).toFixed(2);
    return `<div class="entry${index === state.cursor ? ' current' : ''}" id="row-${index}"
      role="option" data-index="${index}" aria-selected="${mark === '*'}">
      <span class="marker" aria-hidden="true">${mark}</span>
      <span class="size">${size(entry)}</span>
      <span class="bar"><span style="width:${width}%"></span></span>
      <span class="name">${entry.name}</span>
      <span class="sr-only">${note}</span>
    </div>`;
  }).join('');
}
