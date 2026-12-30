# Interactive explorer (`sweep explore`)

The keyboard-driven explorer uses one immutable result to navigate, sort,
filter, search, inspect and mark entries. Marking changes nothing on disk.
Only [manual Sweep](#manual-sweep) can delete entries, after explicit
confirmation: on Apple silicon with writable local APFS, and on
[Linux](#linux) with writable local ext4 without case folding. Rescans
and live inspections make new observations. Cargo Review cannot delete
anything. The Linux live inspection reads metadata, the mount table and
`/proc`.

```bash
sweep                         # explore the default targets in Midnight
sweep --no-theme              # use your terminal’s background and colors
sweep explore                 # explicitly explore the default targets
sweep --home                  # explore your home directory (or: sweep explore --home)
sweep explore --no-theme ~/Developer
sweep explore ~/Developer ~/.cache
sweep explore ~/Library/Caches --sort logical --min-size 10MB
sweep explore . --exclude node_modules --workers 4
sweep | less                  # not a terminal: the report, as before
sweep --json                  # report options always print the report
```

Bare `sweep` opens the explorer only when **stdin and stdout are both
terminals** (and `TERM` is not `dumb`) and no report-only option is given
(`--json`, `--depth`, `--top`, `--no-progress`, `--timings`). Otherwise it
prints the [default-target report](cli.md), or the home report with
[`--home`](cli.md#scan-your-home-directory). `sweep explore`
without a capable terminal exits 1 with:

```text
sweep: 'explore' needs an interactive terminal (stdin and stdout must be a TTY and TERM must not be dumb); use 'sweep scan' for a report or 'sweep scan --json' for machine-readable output
```

and writes nothing to stdout. Progress requires a terminal on stderr with
`TERM` other than `dumb`. Redirected streams receive no terminal controls.

Both platforms share `--exclude`, `--workers` and `--probe` with `scan`.
macOS also accepts `--cross-devices`. Use `--sort allocated|logical`
to set the initial measure and `--min-size`, `--older-than` and
`--newer-than` to set the initial Explorer filters. Add `--age-source tree`
to include descendants in the date. Use `--sort tree-modified` for newest
first with allocated sizes. The two choices are independent.

## Themes

Interactive `sweep` and `sweep explore` start in **Midnight** by default.
Use `--no-theme` to keep your terminal’s own background and ANSI palette
for one launch. This overrides `SWEEP_THEME` for that session.

```sh
SWEEP_THEME=midnight sweep explore .
SWEEP_THEME=paper sweep explore .
SWEEP_THEME=terminal sweep explore .
SWEEP_THEME=mono sweep explore .
NO_COLOR=1 sweep explore .
```

**Midnight** pairs mint and gold with a dark canvas. **Paper** uses pine
and umber on a warm light canvas. Both need truecolor (24-bit RGB) support
throughout the terminal session, including any multiplexer. If support is
limited, use `--no-theme` or set `export SWEEP_THEME=terminal` in your shell
profile to keep **Terminal** as your default. Sweep ignores `COLORTERM`
when choosing a theme and never queries or changes the terminal palette.

A nonempty `NO_COLOR`, including `0`, overrides even `--no-theme` and selects
**Mono**. Mono keeps reverse video and emphasis without requesting colors.
An empty `NO_COLOR` has no effect. Theme names are lowercase. Unset or empty
`SWEEP_THEME` selects Midnight. Unknown or non-Unicode values silently
fall back to Terminal.
Theme selection leaves reports, JSON and terminal detection unchanged.

The focus band tracks the cursor. The first column shows selection status.

| Mark | Meaning |
|---|---|
| `*` | You selected this entry. |
| `+` | A selected folder includes this entry. |
| `-` | This folder contains selected entries. The folder itself stays unselected. |

Follow `-` from Overview through Explorer to find your selections. When you
highlight a folder marked `-`, the status line shows how many entries you
selected inside it if space allows. Press **i** to see the count in Details.
A `!` in the next column signals incomplete data or errors. The colors of
usage bars convey size only. Manual Sweep still opens on **Cancel** and
Review stays read-only.

![Midnight and Paper at 40×10 with target selected and node_modules focused](screens/theme-narrow.png)

| Compare | Look for |
|---|---|
| [Explorer at 80×24](screens/theme-explorer.png) | The badge, active view, fractional bars and selection total |
| [Marked and incomplete](screens/theme-focused.png) | The cursor on a row with both `*` and `!` and a lower-bound size |
| [Help](screens/theme-help.png) | Highlighted keys and a small broom in spare space |
| [Cancel focused](screens/theme-confirm.png) · [Delete focused](screens/theme-delete.png) | The active choice and the effect of Enter |
| [Terminal and Mono](screens/theme-terminal.png) | The same view using a sample terminal palette and reverse video |

These are Ratatui `TestBackend` frames from one synthetic fixture, typeset
in a fixed grid. The captions sit outside the terminal. Actual fonts, ANSI
colors and dimming vary.

Midnight and Paper show a broom during the initial scan and at the top
of Help when there are 10 × 5 spare cells in a region at least 64 columns
wide. Long paths and waiting messages below the broom keep their full row.
The broom gives no progress estimate.

Sweep draws a transparent PNG over blank, themed cells in recognized
direct sessions. The corners, gaps between bristles and padding show
the same background as the surrounding text, even if the terminal
changes the opacity of cell backgrounds.

- iTerm2 3.5.6 and later use Kitty graphics. The inline file command
  replaces the underlying cells, so it cannot preserve their background.
  Sweep checks `TERM_PROGRAM_VERSION` to account for the reversed row
  and column settings through 3.6.4.
- WezTerm uses its inline file command and requires a numeric `WEZTERM_PANE`.

Sweep checks the environment without querying the terminal. If a
recognized terminal silently ignores the overlay, the space stays blank.
The block drawing would show through the transparent pixels.

When the operating system supplies pixel dimensions at startup or resize,
Sweep chooses a PNG with matching padding around the 96 × 96 artwork.
The bundled images cover placements from twice as tall as wide to twice
as wide as tall. Outside that range, or without pixel dimensions, the
font can affect the broom's proportions.

Older or unrecognized iTerm2 versions, other terminals, detected
multiplexers and SSH sessions use the block drawing. Its bristles
move during the scan and pause while a slow read is listed.

To inspect the original cell data, run
`SWEEP_CAPTURE_THEMES=1 cargo test --locked --lib tui::sweep::tests::themes::explorer_and_confirmation -- --exact --nocapture`.
The test prints each captured frame as JSON after the `FRAME` marker.

## Keyboard shortcuts and status

Look at the **last terminal row** for the controls that work in the
current view. Opening a dialog, focusing Details or editing a field
replaces the list shortcuts. Close it to see the list shortcuts again.
Narrow layouts shorten the labels and omit less common commands as whole
groups. Press `?` when browsing for the full keyboard reference.

The row immediately above shows status, such as the selection total or
refresh state. A scroll position, when present, sits at the right. During
manual confirmation the buttons stay on that row. At 40×10 most reviews
have four fixed warning rows and two scrolling preview rows. A review
with named pipes has five fixed warnings and one scrolling row. With
the initial focus, Enter cancels.

```text
 [ Cancel ]    Delete              1 / 5
 ↑↓ scroll  ←→ choose  Enter  Esc cancel
```

Moving focus changes the brackets and keeps the position aligned.
After Review remaining, the skipped group count follows the position.
The Sweep report keeps one line of guidance above the status row.
An ordinary preview counts wrapped rows. Reports and previews with
skipped groups or current contents count logical items, even when a
path wraps across several pages. Very long positions use compact digits
or move to the header so the controls remain visible.

## Screens

Captures are the golden renders from `tests/golden/tui-*.txt` with colour
and blank rows removed. `<t>` replaces wall-clock durations. The in-memory
provider used for these listings has no native executor, so Selection
shows **Sweep unavailable**. The `W` shortcut appears when you have marks
and can start [manual Sweep](#manual-sweep).

Explorer (120×40, trimmed): selection mark, size (`≥` for lower bounds), bar
and percentage of the parent in the active measure, type, name, entry count
and modification date.

```text
 sweep  1 Overview  2 Explorer  3 Largest files  4 Selection  5 Search  6 Artifacts  7 Review   allocated · sort size ↓
 /r  INCOMPLETE
         Size                       % Type  Label                  Name                                 Items Modified
     420.0 MB █████████▍        58.3% dir                          cache/                                   4 2024-01-02
     300.0 MB ██████▋           41.7% dir                          apps/                                    2 2024-01-02
       4.1 KB                    0.0% file                         .hidden                                    2024-01-02
       4.1 KB                    0.0% file                         名前.txt                                   2024-01-02
          0 B                    0.0% dir                          empty/                                   0 2024-01-02
 ↑↓ move  ← up  Enter open  Space mark  / filter  f filters  s/S sort  m measure  i/I details  F search  ? help  q quit
```

### What Overview covers

Press **1** for Overview. A single directory can open directly in Explorer.
The heading tells you which locations the totals describe.

| Heading | What Sweep was asked to scan |
|---|---|
| **Default targets** | Known locations for this platform, chosen by bare `sweep` or `sweep explore`. Sweep counts absent optional targets separately. |
| **Home directory** | `sweep --home` or `sweep explore --home` found a directory at `HOME`. An empty directory shows 0 entries. |
| **Home · symlink not followed** | Sweep measured only the symbolic link at `HOME`. Its target remains unscanned. To scan the directory it points to, pass that directory to `sweep explore PATH`. |
| **Home · regular file** | The sizes and completion status describe just the file at `HOME`. |
| **Home** | Sweep could not determine the entry type or found another kind of entry. Check the scan status and the location row. |
| **Selected path** | One explicit path, including `~`, or a directory chosen with `O` or `R`. |
| **Selected paths (N)** | All N requested paths, including missing, inaccessible, nested and duplicate paths. Overlaps count once in the totals. |

[`--home`](cli.md#scan-your-home-directory) replaces the default list and can
leave out targets outside your home. Overview uses the type recorded in the
displayed scan. If `HOME` changes on disk, press **r** to rescan.

**Complete for this scope** means Sweep finished without a gap in the
requested scan. It may still cover only part of a disk. Exclusions, filesystem
boundaries and already visited entries can contribute to the skipped
count. A missing requested path or a permission gap makes the result
**INCOMPLETE**. An interrupted scan is **PARTIAL**. In either case,
`≥` marks lower bounds. Press **e** for [Diagnostics](#scan-diagnostics).

For example, the three requests below include a directory, one of its
subdirectories and a missing path. The subdirectory's 420 MB is already
in the 720 MB total.

```text
 sweep  1 Overview  2 Explorer  3 Largest files  4 Selection  5 Search  6 Artifacts  7 Review   allocated · sort size ↓
 Selected paths (3) · 11 entries in <t>
 INCOMPLETE · 1 requested location is missing · ≥ marks lower bounds
 Allocated ≥ 720.0 MB · logical ≥ 720.0 MB · unique ≥ 420.0 MB · 7 files · 4 dirs (overlaps counted once)
 Free now 200.0 GB of 500.0 GB · /
 macOS may count purgeable space, like caches it clears automatically.
         Size                       % Location                                       Scan elsewhere · sweep explore PATH
     720.0 MB ████████████████ 100.0% /r
     420.0 MB █████████▍        58.3% /r/cache  (included in /r)
 !           ? /nope  (missing)
 ↑↓ move  Enter open  Space select  O Change scope  Tab views  m measure  i/I details  e Diagnostics  ? help  q quit
```

Press **O** to [change scan scope](#change-scan-scope) in this session.
Press **r** to repeat the current scan or **R** to scan the highlighted
directory. Overview keeps the installed heading and totals until the
replacement succeeds.

The volume can include data outside the listed locations, and the scan can
span volumes or count hard links more than once. Subtracting scan totals
from volume usage cannot tell you how many bytes remain unscanned.

**Free now** shows the filesystem space available to your account.
**Estimated for important writes** includes that space and space macOS
may free automatically. Never add the two. The estimate can be absent
even on a volume with plenty of free space. See the
[measurements and display rules](accounting.md#free-now-and-macos-availability-rust).

Press **?** in Overview for the explanation, then scroll for every full,
escaped mount path and its figures. Overview leads with the first
writable local mount (otherwise the first mount). A `+N` beside it counts
additional mounts. APFS volumes in one container share capacity. Sweep
never sums them. A narrow screen shortens the name first. Exclusions
retain their line, followed by the estimate or `? estimate` where it
fits, and the last row always shows the active shortcuts.
After a manual Sweep, both figures disappear during refresh and stay
hidden after a stop or failure until a fresh scan and volume lookup succeed.
No change in capacity is attributed to the operation.

The following terminal captures use the production renderer with synthetic
paths. The 100×16 Midnight view uses the [same Data figures as the disk
report](cli.md#reading-sweep-disk).

![Overview showing Free now and the separate estimate](screens/capacity.png)

At 40×10, the monochrome fallback and its first Help page fit without
losing the final row. The [narrow estimate](../tests/golden/tui-capacity-40x10.txt)
uses the second line.

![Monochrome Overview and Help at 40×10](screens/capacity-narrow.png)

### Change scan scope

On macOS and Linux, press **O** while browsing, including when Explorer
opened directly in a directory. Leave Review or any open dialog first.
For example, start with `sweep explore project-a project-b`. Choose
**Home**, then **Default targets**, then **Previous paths** to scan
both projects again. Each change uses the same session settings, including
exclusions, filesystem boundaries and worker count. The Applications
scope never runs probes. The other scopes keep the session's probe setting.

1. Move with **↑**/**↓** or **k**/**j** and press **Enter**. **Directory…**
   accepts an absolute path anywhere on the machine, `~` or `~/folder`.
   The editor treats text literally, including spaces. **Ctrl+U** clears
   the line. A final symlink cannot serve as a directory. If the session
   lacks an absolute `HOME`, use an absolute path. Home and an explicit
   path to the same location are separate choices.
2. Check the proposed locations. Use the arrows, **PgUp**/**PgDn** or
   **Home**/**End** to read wrapped paths, even at 40×10. **Esc** backs
   out. Browsing the choices and editing a path do no filesystem work.
   Choosing the active scope suggests **r**.
3. Check the counts of ordinary marks and Review selections, including
   hidden ones. With either selection, **Cancel** has focus. Use **→**
   or **Tab** to focus **Scan** and press **Enter**. If default locations
   need discovery, **Resolve** requests it in the background. If a fresh
   list differs from the preview, check and confirm the revised list
   before traversal starts.

These [100×18](screens/scope-warning-100x18.png) and
[40×10](screens/scope-warning-40x10.png) previews show **Cancel**
focused with one ordinary mark and two Review selections hidden by a filter.

**Pending** identifies the new request. You can browse the original scan
while Sweep works. Selection edits, Review, other scans and manual Sweep
are unavailable until the change finishes. **Esc** while browsing or
**Ctrl+C** cancels the change. If you cancel, the scan fails or no location
is readable, Sweep keeps the original scan, both selections and previous paths.
Run live checks again before relying on Review observations.

A successful change clears both selections, the Review plan and its live
observations, even when paths overlap. Explorer clears the local name
query (`/`) and keeps the filters set with **f**. Press **c** there if
the new location looks empty. Search starts over. An empty directory is
a valid result. An incomplete scan with readable entries shows lower
bounds and [Diagnostics](#scan-diagnostics).
The chooser remembers one explicit path list in this session, in request
order including duplicates. Leaving an explicit scope with **R** also
saves it. Moving between Home and Default targets keeps the saved list.
**r** and **R** still [revalidate ordinary marks](#selection-contract).
After manual Sweep, finish the required refresh before changing scope.
If it stops or fails, press **r** to retry.

### Compare applications

Press **O**, choose **Applications…** and check every directory and role.
Choosing and editing locations is passive. **x** clears the proposal,
**-** (the minus key) removes the last directory and **a** adds a source.
Type an absolute directory or a path under `~/` and press **Enter**.
Use **↑**/**↓** to read a long proposal.

* On macOS the suggestions are `/Applications` and `~/Applications` when
  Home is available. Add another **Bundles** directory to compare copies.
  System applications under `/System/Applications` require an explicit choice.
* On Linux each **Desktop** directory holds launch descriptions. Sweep
  suggests the `applications` subdirectories under the user and system
  [XDG data locations](https://specifications.freedesktop.org/basedir/latest/),
  in priority order. **f** adds a **Files** directory. For example, add
  `~/bin` to measure files directly inside it. With no Files locations,
  launcher targets stay unresolved. Sweep never adds locations from a launcher.

**C** toggles **Include caches** in this preview. It starts off. Enabling
it adds a separate **Caches** location at the end, within the same limit
of 64 locations. Scanning includes the full trees and can take time.
The cache location alone supplies no application records or launcher targets.

Choose **Scan** with **→** and press **Enter**. Cancel has focus if you have
marks or Review selections. If the suggested directories or resolved paths
change, check the revised preview and confirm again. A successful change
clears both selections and opens the list. A failed or cancelled switch
keeps the prior scan. A readable, empty directory counts as a result.
If no selected directory is readable on an ordinary rescan, the previous
list stays available. A required refresh after removal can instead report
that all selected locations are missing.

The list compares direct children of these directories. Ordinary scanning
still measures the full trees. **S** reverses allocated size within each
group. Ties keep native path order. A measured **0 B** is a number,
**≥** marks a lower bound, and unknown sizes stay last. Hard links count
[per path](accounting.md#selection-accounting-explorer). Duplicate roots
and multiple references to the same entry contribute one measurement.
Adding rows cannot predict space freed. Sweep leaves external caches
and profiles out of this comparison.

| Key | In Applications |
|---|---|
| **i** | Read the full path, measurement, source records, declarations and gaps. Scroll with the arrows. **[** and **]** page through groups of eight sources. |
| **Enter** | Reveal the measured entry in Explorer, temporarily clearing filters. On an unresolved row, open the explanation. |
| **Esc** | Return from the visit to the same row, close a panel or leave the list. **A** reopens it within this scope without rescanning. |
| **C** | Inspect a possible cache match. Use **[** and **]** to compare competing declarations. **Enter** reveals the measured cache. |
| **c** | Inspect all locations, unread and skipped counts and discovery limits. |
| **r** | Rescan the same locations. **Ctrl+C** keeps the previous comparison. |
| **?** | Open local Help. The ordinary views retain **1** through **7**. |

**Space** and **W** do nothing anywhere in Applications.
When you enter ordinary Explorer its normal controls apply. A removal
invalidates the list until the [required refresh](#manual-sweep) succeeds.

#### macOS example

In the [wide Details frame](../tests/golden/tui-applications-macos-140x30.txt)
both copies declare Atlas and `org.example.Atlas`. The renamed copy uses
more allocated space despite having fewer logical bytes.

```text
› 33.0 KB  bundle  Atlas  /home/u/Applications/Renamed.app
   8.7 KB  bundle  Atlas  /Applications/Atlas.app
```

Each verified [bundle](https://developer.apple.com/library/archive/documentation/CoreFoundation/Conceptual/CFBundles/BundleTypes/BundleTypes.html)
is one measured `.app` tree including embedded helpers. Its
`Contents/Info.plist` must be a supported UTF-8 XML dictionary declaring
`CFBundlePackageType` as `APPL`, a usable `CFBundleIdentifier` and a
single-component `CFBundleExecutable` naming a scanned regular file in
`Contents/MacOS`. A missing main file, binary plist or invalid declaration
leaves an observed **folder** with its own reason, after the verified
bundles. A folder can have complete traversal and incomplete metadata.

#### Linux example

The [40×10 list](../tests/golden/tui-applications-linux-40x10.txt) and
[wide Details frame](../tests/golden/tui-applications-linux-details-140x30.txt)
show two different desktop IDs naming one Atlas file. The third target
lies outside the selected Files locations.

```text
› 8.2 KB  file size  Beacon          /opt/files/Beacon
  4.1 KB  file size  Atlas · 2 refs  /opt/files/Atlas.AppImage
  Installation size unknown  Other   /system/applications/outside.desktop
```

Sweep reads the main `[Desktop Entry]` group of direct `.desktop` files.
Only `Type=Application` with a single literal absolute
[`Exec` path](https://specifications.freedesktop.org/desktop-entry/latest/exec-variables.html)
can identify a measured regular file. Arguments, quoting, field codes,
bare commands, D-Bus activation and missing or excluded files leave a gap.
Sweep never searches `PATH` or runs `Exec` or `TryExec`. A file's size
cannot establish installation size or method. A suffix cannot verify
AppImage format. The launcher itself never supplies a payload size.

For matching [desktop IDs](https://specifications.freedesktop.org/desktop-entry/latest/file-naming.html)
in these directories, the first has priority. A stale record never promotes
a later one. A **Shadowed** declaration can still identify a separate file.
When several records name one file, the list prefers an active declaration
for its label and Details keeps every record in source order.
An inaccessible earlier source can leave precedence uncertain.
Nested launchers stay outside the list. When a directory in the same or an
earlier source could supply the same ID (`org/atlas.desktop` and
`org-atlas.desktop`), Sweep flags the uncertainty without reading it.
[`Hidden=true`](https://specifications.freedesktop.org/desktop-entry/latest/recognized-keys.html)
masks lower entries. `NoDisplay` concerns menus. Details applies
`OnlyShowIn` and `NotShowIn` in `XDG_CURRENT_DESKTOP` order.
Names and IDs are declarations from the
listed record. See the [read and discovery limits](architecture.md#application-records).

#### Inspect a possible cache

1. Open **O → Applications…**, press **C** and check the proposed
   **Caches** path before choosing **Scan**. On macOS it is
   `~/Library/Caches`. On Linux Sweep uses an absolute `XDG_CACHE_HOME`.
   Unset, empty and relative values use `~/.cache`. The preview explains
   an ignored relative override. If Sweep needs Home and cannot find it,
   it shows a gap. It never uses the working directory as a substitute.
2. Select an app and press **C** again. **i** opens application Details
   and lowercase **c** shows coverage. Discovery off, an unsupported rule,
   an absent entry and a path that could not be checked have different
   explanations. An unreadable path has unknown size. A measured empty
   directory can show **0 B** and an incomplete measurement shows **≥**.
3. **Enter** on a measured match reveals that exact directory in Explorer,
   even through a filter. Browse its children. **Esc** retraces the visit
   to the same cache and source. Leave Applications to recover the earlier
   Explorer position and filters. Navigation never changes marks.
4. **r** rebuilds the comparison from the same scope and rechecks existing
   marks by path and identity. Cancelling a rescan keeps the previous
   comparison. **A** reopens Applications from ordinary browsing.

The [supported rules](research/sources.md#application-cache-evidence) cover
the standard Godot 4.5 editor layout. A [renamed macOS bundle](../tests/golden/tui-applications-caches-macos-140x30.txt)
can suggest `~/Library/Caches/Godot` through its verified declaration.
Two copies can point to the same directory. The
[Linux example](../tests/golden/tui-applications-caches-linux-40x10.txt)
uses an active `org.godotengine.Godot.desktop` entry with `Exec=godot %f`.
It suggests `godot/` inside the selected cache home. Sweep neither searches
for this command nor runs it. Installation size stays unknown. An eligible
local launcher can also identify one measured file.

A match cannot identify the writer. Several apps or copies may share a
path. A portable layout or another session's settings may put files
elsewhere. Cache measurements stay separate from the installation list
and its sort order. Files may reappear. Removing them can disrupt running
apps or lose work.

#### Remove one download and keep the plugin

Consider a cache containing `downloads/archive`, `plugins/example/keep`
and 17 Unix sockets. The [Toolbox example](research/sources.md#application-cache-evidence)
uses a test-only association. In a real session you can browse such a tree
directly in Explorer. Sweep has no general Toolbox rule.

* Close the app if appropriate. A socket name alone tells you nothing
  about activity. **W** on the socket alone or on its enclosing folder
  cannot authorize deleting the socket. Dismiss the review with **Esc**.
* **s Review remaining** would propose **both** `downloads/` and
  `plugins/` in this example. That is five operations, including the
  plugin. Cancelling restores the folder mark if the scan and reduced
  selection are unchanged.
* To keep the plugin and both folders, explicitly unmark the parent and
  any other entries. Mark only `downloads/archive` with **Space**. Check
  **4 Selection** and press **W**. The review should show **1 entry · 1 root**
  and the archive path. Hidden marks count. A marked directory includes
  its descendants. Cancel if the review includes anything else.
* **Enter** on **Cancel** keeps the mark. To permanently remove the file,
  reopen **W**, press **→**, wait for **Delete** to show focus and press
  **Enter**. Only [manual Sweep](execution.md#confirmation-boundary) can
  perform the operation, subject to its platform, permission and live
  checks. **V** recalls the receipt. Wait for the required refresh and
  reopen **A** then **C** for current measurements. If refresh fails,
  **r** retries the scan without repeating removal.

### Largest files and Selection

In these 80×24 views, `+` marks an entry included through a selected
directory. The second hard link is marked `(link)`.

```text
 sweep  1  2  Largest files  4  5  6  7                 allocated · sort size ↓
 INCOMPLETE · Regular files ≥ 100.0 MB (allocated) · 3 files · 720.0 MB
         Size      % Label            Path
     300.0 MB  41.7%                  /r/apps/big.bin
+    300.0 MB  41.7%                  /r/cache/hl (link)
+    120.0 MB  16.7%                  /r/cache/data
 ● 1 selected · 420.0 MB allocated
 ↑↓ move · Enter go to · Space select · t threshold · / filter · ? help · q quit
```

```text
 sweep  1  2  3  Selection  5  6  7                     allocated · sort path ↑
 Selected entries · Sweep unavailable
 1 selected (0 inside a selected directory, counted once) · logical 420.0 MB · …
 Unique within the selection 420.0 MB · 300.0 MB also linked from outside it (1…
         Size      % Type  Label            Path
*    420.0 MB  58.3% dir                    /r/cache/
 ● 1 selected · 420.0 MB allocated
 ↑↓ move  Enter go to  - unmark  U clear  m measure  i/I details  ? help  q quit
```

Hostile names are quoted and escaped, never interpreted
(`tests/golden/tui-hostile-120x40.txt`):

```text
 sweep  1 Overview  2 Explorer  3 Largest files  4 Selection  5 Search  6 Artifacts  7 Review   allocated · sort name ↑
 /r
         Size                       % Type  Label                  Name                                 Items Modified
       4.1 KB ██▎               14.3% file                         "\x1b[2Jclear"                             2024-01-02
       4.1 KB ██▎               14.3% file                         é                                          2024-01-02
       4.1 KB ██▎               14.3% file                         "tab\there"                                2024-01-02
       4.1 KB ██▎               14.3% file                         é                                          2024-01-02
       4.1 KB ██▎               14.3% file                         "\u202eevil.txt"                           2024-01-02
       4.1 KB ██▎               14.3% file                         日本語のファイル名.txt                     2024-01-02
       4.1 KB ██▎               14.3% file                         "\xff\xferaw"                              2024-01-02
 ↑↓ move  ← up  Enter open  Space mark  / filter  f filters  s/S sort  m measure  i/I details  F search  ? help  q quit
```

Layouts degrade down to 40×10; below that a "terminal too small" message is
shown with the required size and the current way to quit, return or cancel.
Help scrolls by wrapped rows using ↑/↓, PgUp/PgDn and Home/End.
Details are a side panel from 120 columns, a modal below.

Details scroll (`tests/golden/tui-details-scroll-{top,end}-40x12.txt`,
`tui-details-panel-focused-120x14.txt`): fields are wrapped to the width with
a hanging indent after the 15-column label (wide characters are never
split). The status row shows how many lines are hidden above and below.
When you return focus to the list, the count stays labeled **Details**.
Skipped entries say "not measured (skipped by policy …)". Unreadable and
not-scanned entries keep their state, never zero.

```text
 s┌ Details ─────────────────────────┐↓
 …│Path           /r/very-long-direct│前
  │               ory-name-that-will-│
  │               not-fit/深い階層の │…
  │               ディレクトリ名前/  │
  │               ファイル名がとても │
  │               長いファイル.bin   │
  │Name bytes     \xe3\x83\x95\xe3\x8│
  │               2\xa1\xe3\x82\xa4\x│
  └──────────────────────────────────┘
                                ↓30 more
 ↑↓ scroll · PgUp/PgDn page · Esc close
```

### Artifact labels and the artifacts view

The classification ([classification.md](classification.md)) runs once per scan
result on the query thread. The explorer listing gains a **Label** column
(from 80 columns): `ecosystem/kind`, `~` inferred, `?` ambiguous, `↳`
inherited from an ancestor, `+` more labels (see the details). Plain data has
no label. The details show the label, confidence, evidence (basis, rule,
source) and provenance. The filter form filters by ecosystem, role and
unclassified storage; filters never change totals.

View `6`, **Artifacts**: storage by ecosystem (exclusive attribution; the rows
plus *unclassified* add up to the scan total) with the number of **sources**
(labelled entries the group's bytes come from), `g` cycles the grouping, Enter
on a group lists its sources: **Attributed** is what the source contributes
to this group (the column adds up to the group's size), **Subtree** its
inclusive size (nested ones overlap), **Root conf.** the confidence of its own
label. In a confidence group the two can differ: a recognized
`~/.claude/projects` provides the *inferred* group with its transcripts
(inherited labels are at most inferred). Structural sources (tool homes,
projects, source trees) are marked `*`: they provide their otherwise
unlabelled contents. Enter on a source opens its location in the explorer, Space selects it (the ordinary
selection: totals never double count), `u` lists the directories where
unclassified storage sits, Esc goes back. While the analysis is pending the view
says so and every other view keeps working; a failed analysis is stated and
the explorer works without labels. A rescan invalidates the analysis with its
result.

```text
 sweep  1 Overview  2 Explorer  3 Largest files  4 Selection  5 Search  6 Artifacts  7 Review   allocated · sort size ↓
 Storage by ecosystem · allocated · each entry's own bytes in exactly one group
         Size      %   Sources Group
       2.0 MB  57.1%         3 Rust
     500.0 KB  14.2%         2 Node.js
       1.0 MB  28.7%           unclassified: no label describes it
 ↑↓ move · Enter sources · g grouping · u unclassified · m measure · F search · r rescan · ? help · q quit
```

```text
 sweep  1 Overview  2 Explorer  3 Largest files  4 Selection  5 Search  6 Artifacts  7 Review   allocated · sort size ↓
 Rust · 3 sources · allocated attributed · subtree sizes overlap · * tool home or project (other contents)
   Attributed     Subtree Root conf. Ecosystem/kind     Path
       2.0 MB      2.0 MB recognized rust/build         /r/app/target
       4.1 KB      4.1 KB inferred   rust/source*       /r/app/src
          0 B      2.0 MB inferred   rust/project*      /r/app
 ↑↓ move · Enter go to · Space select · m measure · i/I details · F search · r rescan · ? help · Esc back · q quit
```

## Scan diagnostics

**Coverage** counts entries Sweep could not read during traversal. A
waiting read is still pending. One unreadable folder may hide an entire
subtree. A file with missing metadata has an unknown size. A measured
`0 B` is a real value. **≥** means at least the displayed amount. The
count cannot tell you how many bytes are missing.

![The pending read and the completed Diagnostics summary at 40×10 in Mono](screens/diagnostics-40x10.png)

After the scan, press **e** in any ordinary browsing view. Overview shows
the shortcut for issues, skipped entries, incomplete results or target
fallbacks. When Sweep could not read a target setting, **d** on the
summary lists every affected target and reason for this scan. This
includes explicit paths because classification also uses the registry.
Fallbacks do not change scan coverage. Cargo Review keeps its own **D**
diagnostics.

1. Choose **All issues** or one cause and press Enter. To narrow the list
   first, press **f** on the summary, choose a requested root and press
   Enter. A nested or duplicate request can include the same records as
   another request. **All roots** counts each recorded issue once.
2. Move with the arrows or page keys. End goes to the last issue, even
   beyond the 200 details included in CLI reports. A wider list previews
   the selected record. Press **i** at any width for the full, scrollable
   path, operation, reason and effect on measurements. Permission denied
   and operation not permitted are separate causes. The latter can reflect
   privacy controls, a sandbox or another rule. The error alone cannot
   identify which one applies.
3. Press Enter to visit the recorded entry in Explorer. If only the folder
   was recorded for a vanished child, Enter shows that folder. A root
   symlink stays in Overview. A failed root lookup has no entry to open,
   so Enter shows its record. Sweep never looks up a replacement by name.
4. Esc retraces the visit, record and list back to the original view.
   The visit temporarily sets aside Explorer's filters and cursor. If you
   change the measure during the visit, the cursor follows the original
   entry through reordering. If the restored filter hides that entry,
   its Details panel closes. Marks stay in the ordinary selection.
   Use **i** to inspect a single entry, or **f** in Explorer to show only
   incomplete entries.

![The cause counts and an inaccessible requested root at 80×24 in Midnight](screens/diagnostics-80x24.png)

### Why 275 can lead to 280 records

In the [80×24 scan capture](screens/coverage-80x24.png), one read is
pending and 275 entries are unreadable. The finished fixture contains
the following evidence.

| Evidence | Count | Effect |
|---|---:|---|
| Traversal failures | 275 | File metadata, directory opens or directory listings failed. Affected totals are lower bounds. |
| Requested root issues | 2 | One inaccessible root and one missing explicit root could not be measured. Absent optional defaults are listed separately. |
| Warnings | 3 | Two children disappeared from the same folder and one requested symlink was recorded without following it. Warnings alone leave coverage intact. |
| Skipped boundary | 1 | Outside the scan scope. Exclusions and boundaries count as skipped, outside the 280 issues. |

An interrupted scan counts unvisited entries and unvisited requested
roots separately, even with no read failures. On small screens these
counts take priority over explanatory text. During a post-Sweep refresh,
**Prior scan** identifies the source. Confirmed removals are hidden.
The refresh status and stop or retry keys remain available. If the refresh
stops or fails, the summary and issue list still show the selected root
on the status row. A new result dismisses the old Diagnostics
and invalidates its destinations. Cancelling an ordinary rescan keeps the
original result.

![The old issues close when the new result arrives. The mark and cursor remain on keep.](screens/diagnostics-refresh.png)

This refresh fixture uses a simulated removal worker. The unreadable
folder `problem` has become a new file. The mark and cursor remain on
`keep`. The scan is still incomplete because another explicitly requested
root is now missing.

The images show synthetic Ratatui `TestBackend` frames with captions
outside the terminal. The [mixed fixture](../tests/support/diagnostic_fixture.rs)
also drives the [full list test](../tests/support/diagnostics.rs) and
[provider counter](../src/tui/sweep/tests/refresh/diagnostics.rs). To
print the cells and reproduce the read count, run

```sh
SWEEP_CAPTURE_THEMES=1 cargo test --locked --lib --test tui -- \
  diagnostics::live_count diagnostics::every_diagnostic \
  diagnostics::projection_hides --test-threads=1 --nocapture
```

The provider counter covers every `MemFs` entry point. In this fixture it
stayed at 23 through 280 detail visits, narrowing, a jump through a hidden
entry and the return to the original listing. The scan stayed at generation
1 with the same single mark. The counter measures the inspection after the
scan has settled. The separate post-Sweep refresh runs its own scan.

## Keymap

The manual Sweep, report replay and post-removal refresh controls below
apply to the [native workflow](#manual-sweep) on Apple silicon and Linux.
In a session without the native adapter, `W` explains why Sweep is
unavailable and never starts preparation.

| Key | Action |
|---|---|
| ↑/k ↓/j · PgUp PgDn ^U ^D · Home/g End/G | move · page · first / last |
| Enter → l | open directory · go to an entry's location (lists) · details of a file |
| ← h Backspace | parent directory (from a top-level location: overview) |
| `[` `]` | previous / next requested location |
| `e` while browsing | open [scan Diagnostics](#scan-diagnostics) |
| `O` → Applications… · `A` | choose [application locations](#compare-applications) · reopen the list in that scope |
| In Diagnostics | `d` target fallbacks · `f` choose a root · Enter list or reveal · `i` full record · Esc back |
| Tab Shift+Tab · `1`–`7` | views: overview, explorer, largest files, selection, search, artifacts, review |
| `m` | measure: allocated → logical → unique |
| `s` / `S` | cycle size, name, modified, tree modified, entries, type / reverse. Largest files skips tree modified |
| `/` | filter the current list by name (live) |
| `f` / `c` in Explorer | edit filters (min size, type, dotfiles, incomplete only, ecosystem, role, unclassified only, modification age) / clear filters |
| `f` / `c` in Search results | edit / clear Search's modification age bounds and source |
| `F` | search the whole scan (^T type, ^N name/path, `>100MB` minimum size token) |
| `t` | largest files: size threshold (default 100 MB) |
| `g` / `u` · Enter · Esc (artifacts view) | cycle the grouping (ecosystem, kind, location, confidence) / where unclassified storage sits · open a group, or go to an artifact's location · back |
| Space | select / unselect (any list; advances in the explorer) · `-` removes in the selection view |
| `U` | clear the selection (asks first) |
| `i` | details of the highlighted entry (side panel from 120 columns, otherwise a modal); again closes the panel |
| `I` | open the details panel if needed and focus it, so the movement keys scroll it (a modal is always focused) |
| in details: ↑/k ↓/j · PgUp PgDn ^U ^D · Home/g End/G · Esc | scroll a line · a page · to the top / end · return focus to the list (panel) or close (modal) |
| `W` outside Review | prepare a manual Sweep of ordinary marks |
| `s` on a blocked Sweep, when offered | keep blocked groups or read-only branches and review the remaining marks |
| `x` or Ctrl+C during manual Sweep preparation or execution | request cancellation. Press Ctrl+C while cancelling to quit |
| `V` outside Review | reopen the latest Sweep report in this session |
| `1` in any Sweep report | open Overview from any scroll position |
| Enter / Esc in the initial report | open Overview / return to the previous view |
| Enter or Esc in a replay | return to the view that opened the report |
| `x` or Ctrl+C during refresh | stop the scan from the report or while browsing. Ctrl+C again quits |
| `r` after an incomplete refresh | retry the same scope with the current marks |
| `D` (selection view) | entries the last rescan dropped from the selection, with the reason (scrollable; Esc closes) |
| `O` while browsing | [Change scope](#change-scan-scope) and preview the locations |
| `r` / `R` on an ordinary scan | rescan the same locations / rescan only the highlighted directory (asks first when something is selected) |
| Ctrl+C | stop an initial scan and browse its partial result; cancel a rescan and keep the original; again, or when idle: quit |
| `q` | quit (in a dialog: answers/closes it) |
| `?` · Esc | help · close a dialog or leave an input |

Text inputs (`/`, `F`, `t`, the filter form's size and age fields and the directory
editor) capture every printable key. Typing `q`, `j` or `r` there never
navigates, quits or rescans. The directory editor rejects bracketed paste
containing control characters. Other inputs remove those characters and
insert the text as one line. Outside an input, including during manual
confirmation, Sweep ignores pasted text.

### Modification age

To find large folders with a recent change, open Explorer and press `f`.
Set **Minimum size** to `100MiB`. Press ↑ to wrap to **Newer than**, type
`7d`, press → for **Tree** and press Enter. Leave the sort on size. A tiny
file deep in a folder can supply its date even if filters hide the file.

- In either age field, ← selects **Entry** and → selects **Tree**. Use ↑↓
  or Tab to move between fields. Enter applies the source and both bounds
  together. Esc discards the age draft. An invalid range keeps the previous
  results. Ctrl+U clears a field. Blank means no bound.
- In Search, finish typing with Enter and press `f`. Search has its own
  source, bounds and sort. Combine age with name, path, type or `>SIZE`,
  or search by age alone. Search still visits children of a rejected parent.
- Outside the form, `c` restores Entry and clears Explorer's filters or
  just Search's age settings. The sort stays in place. Hidden marks still
  count and marking a directory still includes its filtered children.

**Modified** always refers to the entry itself. **Tree modified** uses the
latest modification observed on that entry or a scanned descendant. With
either Tree age or Tree modified sorting, the list shows UTC dates.
`partial` (or `≥` before a narrow date) marks a lower bound. A missing time,
unread directory or policy skip can hide a newer observation. `unknown`
means no usable time. Press `I` and scroll Details to compare both times,
find the escaped contributor path or **this directory**, and read the
coverage explanation. A modification cannot establish last access, use or
whether to delete.

Press `s` to cycle sort keys and `S` to reverse. Tree modified mixes known
and partial dates, newest first. Unknown dates stay last in both directions.
Ties keep name order in Explorer and preorder in Search. Sorting never
switches the age source. Choose Tree with blank bounds to inspect every
otherwise eligible row in the current order.

`Tree Age >7d <30d` excludes both endpoints. A partial observation may
prove a newer-only match. It cannot establish an older or bounded match.
**Uncertain** counts otherwise eligible rows whose age cannot be decided,
separating partial observations from missing dates. A partial date that
proves a match or rules one out is absent from both counts.
See [duration and evidence rules](cli.md#modification-age).

The first tree request runs on the query worker. Until the dates are ready,
the view shows progress. Both views then share the table for this scan.
Editing, sorting and opening Details read only the installed scan.
Installing a rescan (`r` or `R`) or a mandatory refresh rebuilds requested
evidence and evaluates retained durations against the new start time.
During post-Sweep refresh, tree views wait for fresh evidence. Changing
scope with `O` keeps Explorer filters and resets Search on success. A failed
or cancelled ordinary replacement leaves the previous scan in place.

## Manual Sweep

Manual Sweep requires the native explorer with ordinary account
permissions on one of these:

- Apple silicon, writable local APFS;
- Linux on any architecture, writable local ext4 without case folding.
  The account must not be root, its real and effective IDs must match,
  and it must hold no capabilities.

Other providers and unsupported sessions show **Sweep unavailable** with
the requirement. The snapshot can block an unsupported object, incomplete
selection or protected path. After confirmation Sweep checks the live
account, home, volume and filesystem. There is no override. Read the
[protection tables and filesystem risks](execution.md#hard-protections)
for your system before use.

On Apple silicon a scan can also verify your [macOS temporary
directory](execution.md#verified-macos-temporary-directory). Mark only
the files or folders you want **inside** that directory. The directory
itself, its parents, sibling caches and other accounts stay protected.
Marking a protected parent also blocks any nested marks, even with
**Review remaining**. If verification fails, a fresh scan is required
to obtain new evidence. Setting `TMPDIR` cannot change this rule.
If the first scan has finished and the directory check is still pending,
press Ctrl+C to browse the scan with temporary items protected.
Temporary files may still be in use. Close applications using them and
check the exact names before confirming.

1. **Mark ordinary entries.** Press Space in the explorer or another
   ordinary entry list. Open `4` to check the selection. Space or `-`
   there removes a mark. Marking a directory includes all its reviewed
   children, even hidden and filtered entries. Nested marks count once.
   Selecting a symbolic link includes only that link. Different hard
   links are separate names.
2. **Review.** Press uppercase `W` outside Review. Both `W` and `s` use
   only the loaded scan. They make no filesystem calls. Read the effective
   roots, operation count, logical bytes, allocated bytes per path and
   warnings. Released space is unknown.

   A named pipe (FIFO) can be marked on its own or included in a folder.
   The prompt counts each reviewed pipe name once and warns that removing
   pipe names can disrupt jobs. Sweep never connects to a pipe or checks
   whether a job is using it. Check the marked names before confirming.
   For a folder containing pipes, scroll through the current contents in
   deletion order. Each pipe is labelled **named pipe**. After `s`, only
   pipes in the remaining operations count toward the warning.

   **Unix socket** means local programs may use that path to communicate.
   Sweep never tests the endpoint or tries to decide whether it is still
   in use. It keeps the socket and every enclosing folder through your
   outermost mark. A directly marked socket stays blocked.

   For example, mark `Toolbox` containing `run/s-1234abcd` (a socket),
   `run/trace.log` and `downloads/archive`. Press `W` to see why Sweep
   keeps the socket, `run` and `Toolbox`. Press `s` to review two roots,
   `downloads` and `run/trace.log`. The three operations in order are
   `downloads/archive`, `downloads` and `run/trace.log`. If a second
   eligible folder such as `plugins` exists, the review includes it too.
   To remove only the archive, cancel, unmark `Toolbox`, mark the archive
   and press `W` again.

   Classification shows representative direct and inherited labels,
   or an unavailable warning if analysis was unfinished. Labels are
   advisory. The count of label warnings covers only that advice and
   disappears when zero. Unavailable classification has its own notice.
   On narrow screens the pipe count takes priority in the header. The
   pipe warning and both choices stay visible while you scroll to the
   classification advice with ↑/↓, PgUp/PgDn and Home/End.

   **Nothing deleted** means the selection failed a check. Read the
   reasons under each affected top-level item. The counts distinguish
   explicit marks from top-level items when a folder covers other marks.
   Repeated reasons show a count and an example path per affected mark.
   Scroll down to **Details** for the full paths, including the example.
   If a directory check failed, some children may be unexamined.

   **Creation time missing or epoch unverified** means the scan could
   not establish a creation time. Files and directories dated January 1,
   1970 can pass when macOS [explicitly reports the epoch](execution.md#epoch-creation-times).
   Modification time can differ. Sweep verifies the evidence again after
   confirmation, including for a scanned folder containing a marked child.
   On Linux the same date passes when `statx` [reports it](execution.md#linux),
   as on images built with zeroed inode times, for folders above the scan
   too when they are on ext4. A filesystem without creation times, such
   as ext4 formatted with 128-byte inodes, cannot pass.

   **Read-only folder** means the scan found no write bits on a folder
   that would need to lose a child. For example, if you mark `build` and
   `build/cache/archive` is read-only, Sweep can keep the archive, `cache`
   and `build` while offering `build/cache/log` and `build/output` for
   review. A read-only file or empty directory can still be removed from a
   writable parent. Access rules can still deny removal after confirmation.
   Sweep never changes permissions.
   On macOS an ACL can allow a deletion that the mode bits rule out. Sweep
   still keeps such a folder. To include one, change its mode yourself and
   rescan.

   - **`s` Review remaining** keeps sockets and read-only subtrees,
     including any marks inside them. **Kept parent** identifies an
     enclosing folder that stays. A mark directly inside a read-only
     folder stays out. Devices, whiteouts, incomplete coverage and other
     blockers exclude the whole affected mark and all marks inside it.
     Read **Skipped groups**, then scroll through the new totals, roots,
     warnings and deletion order. Check **all** eligible siblings, including
     hidden items and any independent marks. **Details** follows the review.
     Cancel restores the original marks unless a newer edit or scan has
     superseded them. The shortcut is unavailable if nothing remains or
     Sweep cannot isolate the failure.
   - **`4` Selection** restores the original marks and highlights the first
     affected mark when known. Manually removing a folder mark with `-`
     leaves its separately marked children selected.
   - **`r` Rescan** restores the marks before asking for confirmation.
     Check which marks survived and press `W` for a new review. Esc or
     Enter on the blocked screen returns to the original marks.

3. **Choose.** Pause builds and file syncing before deleting. The prompt
   shortens this to "Pause builds and file syncing first." A change between
   the last check and removal can cause Sweep to delete a different file.
   There is no Trash, backup or undo. A stop leaves earlier deletions
   in place. A changed or inaccessible branch may stay while other selected entries
   are deleted. These warnings stay visible as you scroll. The
   prompt opens on **Cancel**. Enter on **Cancel**, Esc, `n`, `q` or Ctrl+C dismisses
   confirmation. Cancelling a reduced review before dispatch restores
   the original marks on the same scan. To permanently delete, use → or
   Tab to focus **Delete**, then press Enter after the new focus appears. ← or Tab
   pressed before that frame resets focus to **Cancel**. A resize
   resets the choice.
4. **Follow progress.** If a mark depends on the macOS temporary directory,
   Sweep must verify it again before the first deletion in the entire batch.
   Losing that binding stops further calls. After checking protections, Sweep
   verifies each folder's immediate contents on entry and checks each name
   before deleting it. If the [folder timestamps changed](execution.md#changed-folders)
   and Sweep can still verify its identity and surroundings, it skips
   the folder and any remaining work inside it. Other reviewed branches
   can continue. If a removal is denied and Sweep can
   [verify the original entry and its surroundings](execution.md#verified-permission-denials),
   it leaves the remaining contents of that folder alone. It keeps the
   necessary parents and continues with siblings outside the folder.
   A denied mark with no selected ancestor affects only that root.
   A failed parent check, other error or uncertain effect stops the request.
   The current path and counts are sampled. Short operations may
   finish between frames. During review preparation or execution, `x`,
   Esc, `q`, `n` or Ctrl+C requests cancellation.
   While **Cancellation requested** is visible, press Ctrl+C to quit
   with status 130. This works whichever key requested cancellation.
   Repeating the other stop keys leaves the session open. During preparation,
   wait for **Sweep cancelled** before starting another preview with `W`.
   Preparation alone produces no execution report. A dispatched native call
   can still finish. On early exit the terminal is restored before the
   [bounded wait for the report](#terminal-safety-and-signals).
5. **Read the outcome.** The report lists entries in operation order and
   distinguishes confirmed removals, failed calls, skipped descendants,
   kept parents, uncertain effects and entries left unattempted by a stop.
   **Partially completed** can include removals after a changed folder
   or a denied entry. **No entries removed** means all work was skipped
   due to folder changes. Repeated changes and denials each show a count
   and an example. Scroll through
   **Operation order** for each path and reason. A failed call can also
   have an uncertain effect. Both counts then refer to the same entry.
   Groups excluded at review stay separate above the operation list in
   the report and its `V` replay. Scroll to **Details** at the bottom
   for repeated snapshot blockers.
   Even with zero confirmed removals, a successful call with an unclear
   result may have deleted an entry. A stop after any confirmed removal is
   partial. Use ↑/↓ or `j`/`k` to read each wrapped row of a long path.
   PgUp/PgDn move a screenful. Home/End or `g`/`G` show the first or
   last page. The position on the status row counts logical items,
   including the summary and heading. Several rows can belong to one item. Enlarging the terminal
   may show earlier rows to fill the last page. Returning to the original
   size restores your position, including within a wrapped path. Scrolling
   sets a new position from the visible page. Reopening the report starts
   at the summary. The report never claims a number of bytes freed.
6. **Resume browsing immediately.** Every dispatched outcome retires the
   confirmation, clears Cargo Review and starts one refresh of the same
   locations. The report stays open until you dismiss it, even if the scan
   finishes first. From any scroll position, press `1` or Enter for
   Overview. Esc goes back to the previous view. If the current folder was
   removed, you return to the nearest surviving ancestor or Overview.
   Press `q` to quit. Keys queued before the report appeared cannot open
   another view.
7. **Edit unfinished marks.** Marks on failed, skipped, kept and
   unattempted entries stay selected, including folders with only some
   contents removed. After `s`, only the marks you confirmed can return.
   They stay subject to the checks of the folder they came from. If that
   folder is or contains your home, Sweep refuses them every time. Unmark
   them to start over. Sweep withholds removed marks,
   marks on or above uncertain effects and all marks if the report was
   lost. Open a location with Enter, use Space to mark or unmark and
   `4` to see Selection. Use `-` to unmark an entry or `U` to clear all.
   Your changes persist through a refresh retry or report replay.
   Search, Largest Files, sorting,
   filters and Details work during refresh. The header shows elapsed time
   and flags [estimated sizes](accounting.md#estimates-during-background-refresh).
   Only confirmed removals disappear. Other operations show their last
   outcome. Labels, label filters, artifact groups and sharing information
   need a fresh scan. `V` reopens the report. Enter or Esc returns to the
   originating view and `1` opens Overview. All three keep new marks.
8. **Check the refreshed selection.** Sweep keeps your current view,
   position and filters where possible. Returning to Overview because the
   folder disappeared closes its filter editor. Search and Largest Files
   keep Details open for a verified entry while the new list loads. If the
   entry was replaced or no longer matches, Details closes. This includes
   rows hidden when Explorer's label filters resume. Only marks
   verified at the same path survive. The status line shows how many
   marks the refresh kept and dropped. In Selection, `D` explains dropped
   marks. Recreated paths can return unmarked. Missing roots and unreadable
   locations keep the ordinary incomplete-scan warnings. Press `W` again
   to review every marked folder. Scroll past the roots and warnings
   to see **Current contents** in deletion order, including new files.
   Check the scope and explicitly confirm again. Pressing `W` while refreshing only
   gives guidance. It never queues an action. Wait for the refreshed view
   before editing the new selection or entering Cargo Review. Sweep ignores
   keys for these actions queued before that view appeared.

To stop refresh from the report or a list, press `x` or Ctrl+C. This
cannot undo a removal. Ctrl+C again quits. If the scan stops or fails,
**Refresh incomplete** appears. You can keep browsing, marking and reading
the report. Sizes stay hidden until a fresh scan arrives. Press `r` to
retry the same scope. If the scanner stopped, restart Sweep. A new cleanup
and Cargo Review stay unavailable during provisional browsing.

### Screenshots

These monochrome captures use synthetic paths. See the tested frames for
[ordinary confirmation](../tests/golden/tui-sweep-confirm.txt),
[reduced review](../tests/golden/tui-sweep-remaining.txt) and a folder
with two pipes at [100×24](../tests/golden/tui-sweep-pipes.txt) and
[40×10](../tests/golden/tui-sweep-pipes-40x10.txt).
The native filesystem checks use separate confined fixtures.

![Blocked Sweep with one failed group](screens/sweep-blocked.png)

The [40×10 confirmation](../tests/golden/tui-sweep-narrow.txt) keeps
both the warnings and the focused choice visible while you scroll.

```text
 PERMANENT DELETION · NO UNDO
 3 entries · 1 root
 Pause builds and file syncing first.
 A stop won't undo earlier deletions.
 Sweep may skip changed folders or
 denied items and delete other entries.
 Snapshot · 4.1 KB logical · 12.3 KB
 allocated per path
 [ Cancel ]    Delete              1 / 5
 ↑↓ scroll  ←→ choose  Enter  Esc cancel
```

![Sampled progress as Sweep enters the marked folder](screens/sweep-progress.png)

The [last page with Details](../tests/golden/tui-sweep-details.txt)
shows the repeated paths after the final operation.
Compare a [verified denial](../tests/golden/tui-sweep-continued.txt)
and [its 40×10 view](../tests/golden/tui-sweep-continued-40x10.txt) with
a [cancellation](../tests/golden/tui-sweep-partial.txt) and
[full success](../tests/golden/tui-sweep-report.txt).
Here is the last page of a longer report at 40×10
while the refresh runs and after it finishes.

```text
 Sweep report
 Removal complete
 removed  /r/build/056.o
 removed  /r/build/057.o
 removed  /r/build/058.o
 removed  /r/build/059.o
 removed  /r/build
 Enter Overview · Esc back · Ctrl+C stop
 Refreshing · scanning · 17s     59 / 63
 ↑↓ scroll  1 Overview  x stop  q quit
```

```text
 Sweep report
 Removal complete
 removed  /r/build/056.o
 removed  /r/build/057.o
 removed  /r/build/058.o
 removed  /r/build/059.o
 removed  /r/build
 Enter opens Overview · Space to mark
 Measurements refreshed          59 / 63
 ↑↓ scroll  1 Overview  Esc back  q quit
```

Here the scanner is deliberately blocked after 661 confirmed removals.
The next folder is already marked. These are the
[40×10](../tests/golden/tui-sweep-provisional-40x10.txt) and
[100×18](../tests/golden/tui-sweep-provisional-100x18.txt) frames with
blank rows omitted. The fixture clock is set to 22 seconds for the display.
See also the [stopped refresh](../tests/golden/tui-sweep-incomplete-40x10.txt)
and [measured response times](performance.md#background-refresh).

```text
 Explorer   Refreshing · 22s · Estimated
 /r
         Size Name
*    175.0 MB next/
       4.1 MB src/
 1 selected · 175.0 MB allocated
 Enter Space mark V report x stop q quit
```

```text
 Explorer   allocated · sort size ↓                               Refreshing · 22s · Estimated sizes
 /r
         Size                 % Type  Name                                          Items Modified
*    175.0 MB █████████▊  97.7% dir   next/                                            25 2024-01-02
       4.1 MB ▎            2.3% dir   src/                                          4,040 2024-01-02
 1 selected · 175.0 MB allocated
 ↑↓ move  ← up  Enter  Space mark  V report  / filter  f filters  s/S sort  ? help  x stop  q quit
```

![Explorer after returning to the surviving directory](screens/sweep-refreshed.png)

## Lifecycle

| Phase | Meaning | Ctrl+C |
|---|---|---|
| Initializing | before the first scan request | quit |
| Discovering | resolving target locations for classification and any default roots (environment, supported configuration and optional `--probe`) on the engine pool | cancel → Failed with a retry shortcut |
| Scanning (resolving / traversing) | `scanner::Phase` from the progress snapshot | cancel → partial initial result; original retained for rescans |
| Scanning (finalizing) | `ScanBuilder::finish`: bounded CPU, not interruptible | initial: message only; rescan: discard replacement when it arrives |
| Scanning (complete) | macOS can still be checking the temporary directory | skip pending checks on the first scan or cancel the rescan |
| Cancelling | cancellation sent; partial initial result or retained original follows promptly | quit at once (exit 130) |
| Browsing | a result is shown; no scan running | quit |
| Failed | an initial scan failed, or a post-removal refresh left a browsable view with sizes hidden | quit |

The progress screen shows entries, directories read, allocated so far (hard
links counted per path), reads in flight and queued, Coverage, elapsed time,
the current path and pending reads ("Waiting Ns on …"). Optional details
give way to Coverage in a small terminal. Sweep has no percentage to show
because the size of the tree is unknown. During a rescan the previous result stays
browsable and the progress appears in the status line. During the
mandatory refresh after a manual Sweep, the previous arena supports
provisional browsing only. The header keeps refresh status visible when
the status line shows the selection or a message. A retry uses the same
scan request. Changing views or replaying the report never starts a scan.

An interrupted or incomplete result is labelled `PARTIAL: interrupted` /
`INCOMPLETE`. Search and Largest files keep this label visible even when
no entries match. Incomplete directory totals carry `≥` for a lower bound.
If Sweep could list a file but could not read its metadata, Explorer,
Search and Selection show `!` and `unknown` with blank bar and percentage
cells. A measured empty file shows `0 B`.

### Who changes the state

`App::update(message, time)` is the only place the explorer's state
changes after `App::start` requests the first scan. It reads no clock and
performs no I/O. The runtime owns the threads, channels, cancellation
tokens and the terminal. It turns what they report into messages and
carries out what the state asks for.

| Into the state | From |
|---|---|
| Key, paste, resize | the input thread, stamped when read |
| Tick, signal | timers and the signal listener |
| Driver event, progress | the scan driver, with its generation |
| Answer, live event | the query and inspection workers |
| Sweep event | the Sweep worker's progress and completion, its controller, and each frame that reached the terminal |
| Lost | a worker that disappeared |

A drawn frame is an observation, not input. It records what the terminal
shows and when, so a key typed before that frame cannot act on it. It does
not move the display clock, so drawing never changes the next frame.

Two things leave the state:

- **Effects** are a list of cloneable requests: start or cancel a scan,
  run a query, inspect, quit.
- **The Sweep action** is one slot that the controller empties once. It
  is not an effect because a confirmed action carries the confirmation
  token, which has no `Clone` and must never exist twice. The action also
  holds everything its job reads (the scan, the bound selection, the
  prepared request), so the controller reads no state to build the job.

Before it starts a job the controller asks the state whether it still
stands behind the action, and before it ends one it asks whether the
completion answers the job the state waits for. Both questions take a
shared reference. The [source guard](../tests/readonly.rs) lists the four
entry points, the questions and the two fields the runtime may read, and
fails on any other use, write or mutable borrow.

## Scanner integration

```
input thread ── bounded(64) terminal events ──┐
driver thread ─ bounded(16) lifecycle events ─┤  generation-tagged
driver ──────── bounded(1) progress, latest-wins
query thread ── bounded(8) answers ───────────┤  query-id-tagged
signal token (SIGINT/SIGTERM/SIGHUP) ─────────┤
tick (250 ms, only while a scan runs) ────────┘
        ▼ crossbeam select! on the main thread: blocks when idle
   App::update(msg) → effects (start/cancel scan, query, quit) → draw
```

* **One `Engine` per session** belongs to the driver. Its fixed pool
  handles each scan, discovery and basic volume lookup. The driver sends
  the filesystem readings first. A [single optional reader](architecture.md#volume-capacity)
  can then supply estimates for the same generation. Help wraps its rows
  on open, resize or a change of data. Rendering performs no I/O.
* **Generations.** Each scan request increments a generation number; every
  driver event and progress snapshot carries it, and `App` ignores events of
  a generation it has replaced. A rescan cancels the running generation
  first; its finalization completes on the driver thread. A late result of an
  old generation can never overwrite a newer one
  (`a_replaced_generation_never_overwrites_the_new_one`).
* **Scope changes.** The chooser uses the installed request and its
  registered targets. Personal folders used for classification stay out
  of the traversal list. The driver compares fresh default paths with the
  confirmed paths in order, byte for byte. A difference ends the generation
  with a new preview. Cancelling a change discards even a finished result
  waiting for delivery. Installing a new scope resets navigation and
  snapshot-derived views together. When a switch ends, Sweep discards
  keys and pasted text read before the resulting screen reached the
  terminal. This also covers input still queued after the first redraw.
  An undersized screen keeps its exit keys available.
* **Latest-wins progress.** The driver forwards only the newest snapshot; a
  slow frame never builds a backlog.
* **Applications.** Only this scope requests [application records](architecture.md#application-records).
  Its scan and prepared rows arrive together. A cancelled lookup leaves
  the installed list intact. Replacing the scan drops its rows and any
  temporary return position. The [cache tests](../tests/support/applications/caches.rs)
  compare several worker counts, native path spelling, redirects, gaps,
  competing copies and an off-tree change of writer. The
  [terminal tests](../tests/support/application_pty.rs) exercise both
  terminal sizes and the [confined workflows](execution.md#reproduction)
  verify the requested effects and survivors.
* **Cancellation** goes through `ScanHandle::cancel`; the scanner contract
  (prompt return, blocked reads abandoned, pessimistic `not_scanned`) makes
  the partial result browsable within milliseconds
  (`cancellation_mid_scan_leaves_a_browsable_partial_result`, with a read
  blocked at a gate).
* **Queries** (including global search, largest files, selection-local accounting and Diagnostics)
  run on one long-lived worker with a latest-wins mailbox per kind; a
  superseded query stops at its next check and its answer is dropped. A
  query that panics is caught on the worker and answered with a failure the
  view shows ("could not be computed"); the worker keeps serving.
* **Tree modified** uses one cancellable worker request per installed scan
  on first demand. Explorer and Search share the completed table. Each
  listing key and Search request carries its own source and a handle to the
  table when needed. A pending tree request leaves no actionable rows in
  that view. Only the current generation, pending request ID and matching
  scan identity can supply a result. Installing a removal projection clears
  the table and cancels pending work. A successful replacement starts fresh.
  See [tree time costs](performance.md#tree-modification-time).
* **Scan Diagnostics** builds its index on first use from
  `ScanResult::issue_records()` and the root records admitted by Overview.
  The worker sorts failures before warnings, then by raw path and operation
  with technical tie breakers. It indexes causes and walks only the affected
  entries' ancestry to find matching requested roots. Repeated warnings
  remain distinct. The app checks the loaded generation, query ID and
  scan identity before installing an answer. Paging reuses the index and
  formats only visible records. Installing a removal projection or replacing
  the scan discards the index and cancels any pending request.
* **Navigation never rescans** (`navigation_never_rescans` counts directory
  opens). Listings are rebuilt when the directory, sort, measure, filter,
  name query, classification or scan changes, or when the removal overlay
  replaces ordinary browsing. Sorting uses precomputed keys and breaks
  ties by name bytes.
* **Rescan reconciliation** (`tui::reconcile`). Navigation (the current
  directory and the highlighted entry) is carried by path bytes. After
  removal, the explorer also checks the folder and highlighted child
  against their previous identities. The *selection* is carried by identity: before the new result is installed,
  each selected entry is fingerprinted in the old result (kind including
  the FIFO and socket distinctions within `other`, object
  identity `(dev, ino, birth time)`, parent directory `(dev, ino)` and
  whether the entry was skipped), its
  path is resolved in the new result (`tui::locate`: the trees and every
  requested root matched to an entry, deepest first, then one binary search
  per component), and the fingerprints are compared:

  | Path in the new result | Fingerprint | Outcome | Reason shown |
  |---|---|---|---|
  | found | same kind, object and skipped status, with matching parent identities for non-directories | **kept** | |
  | found | content changed in place (size, mtime) | **kept** (same object) | |
  | found | different kind (file → symlink, FIFO → socket, file → dir …) | dropped | a different object is at this path now |
  | found | different `(dev, ino)`, or same inode with another birth time (inode reuse) | dropped | a different object is at this path now |
  | found | a non-directory whose parent directory identity changed | dropped | a different object is at this path now |
  | found | either side without metadata, birth time 0, or missing parent evidence for a non-directory | dropped | identity could not be established |
  | found | a skipped row resolves to a measured entry or the reverse | dropped | scan coverage changed between skipped and measured |
  | not found, inside a fully read directory (or below a non-directory) | | dropped | path no longer exists |
  | the requested root it lies under no longer exists | | dropped | path no longer exists |
  | not found, below an unreadable / not-scanned / skipped directory | | dropped | not examined by the rescan (root or parent unavailable, or rescan interrupted) |
  | its requested root is inaccessible, or the rescan was cancelled before the root was resolved or traversed | | dropped | not examined by the rescan (…) |
  | outside every requested root of the new scan (narrower rescan) | | dropped | outside the rescanned scope |
  | found, but marked by **Review remaining** in a folder that no longer matches or encloses it | same | dropped | the folder kept around it could not be verified |

  *Requested scope versus materialized trees.* The new result has two kinds
  of evidence: its trees (what was listed and whether each listing
  completed) and its root records (each requested root with its status:
  scanned, covered, duplicate, missing, inaccessible, not scanned). A
  requested root without a tree still says where the rescan was asked to
  look. Precedence for an entry that is not kept:

  1. **Found** — by descending from any tree or any root record matched to
     an entry (covered and duplicate roots, and aliases the scanner matched
     by identity), then the identity check above.
  2. **Deepest observation** — the deepest ancestor reached in a tree
     decides: a complete listing that lacks the next component, or a
     non-directory, means *path no longer exists*; an unreadable, not
     scanned or skipped directory means *not examined*. A root recorded
     missing that covers the entry wins only if it lies deeper than that
     ancestor; if a listing saw that root exist, the observations conflict
     and the entry stays *not examined*.
  3. **Covering unavailable root** (no tree covers the entry) — missing:
     *path no longer exists*; inaccessible or not resolved: *not examined*.
  4. **The same request** — the roots the entry was reached through in the
     old scan, requested again with byte-identical arguments (this covers a
     request whose record now carries only its lexical path, such as
     `/tmp/x` that used to resolve to `/private/tmp/x`): missing → *path no
     longer exists*; inaccessible, not resolved, or now resolved somewhere
     that does not contain the entry → *not examined*.
  5. Otherwise **outside the rescanned scope**.

  Containment is by whole path components on exact bytes (`/rs` is not
  below `/r`; non-UTF-8 bytes are compared as they are); nothing is
  case-folded or inferred from a lossy rendering. Where the evidence cannot
  tell "gone" from "not looked at", the reason is *not examined*. None of
  these outcomes keeps the selection.

  A mark never follows a rename or another hard link. For an explicit
  file root, the scan records its parent during root resolution. Both
  scans must identify the same parent even if the file appears as an
  ordinary child in one scan and a root in the other.

  An excluded row may have the same path and object as a separately
  scanned root. If a mark on that row would select the measured tree
  after refresh, Sweep drops the mark. Select the measured tree explicitly
  to include it. The status line summarizes the reasons for dropped marks.
  Press `D` in Selection to see each path and reason until the next rescan.

## Measures

| Measure | Meaning |
|---|---|
| Allocated (default) | `st_blocks × 512` per path, like `du`; a hard-linked file counts for every path |
| Logical | apparent length (`st_size`) |
| Unique | allocated with each allocation identity `(dev, ino, birth time)` counted once in the whole scan, owned by its first path in path order |

The measure drives sizes, bars, percentages, size ordering and the minimum
size filter. None of them is "reclaimable" space (see
[accounting.md](accounting.md)).

Largest files (`3`) ranks measured regular files. Its threshold (`t`) and
total use the active measure (`m`). Enter `0` to include measured zeroes,
including sparse files with zero allocation and later hard-link paths with
zero unique bytes. Each matching path gets a row. Use name Search (`F`)
to find a listed file even when its size is unknown.

## Selection contract

* A selection is a set of node ids of the current result, independent of the
  cursor. It can be built from every list (explorer, largest files, search).
* **Effective roots** are selected entries with no selected ancestor.
  Selected descendants of a selected directory are marked `*` but counted
  through the ancestor; unselected descendants show `+` ("included").
* A `-` appears on each enclosing directory that is neither selected nor
  included. Its count covers all explicit marks below it, even nested or
  filtered ones. These indicators leave the selection and its totals unchanged.
* **Logical / allocated** totals sum the effective roots' subtree stats.
  Nothing is counted twice through nesting. Allocated counts hard links per
  path, like `du` and like the explorer.
* **Unique within the selection** is computed for the selection itself, not
  summed from scan-wide `unique` values: the query worker walks the effective
  roots (skipping excluded, other-filesystem and already-visited subtrees),
  adds `allocated` for directories and for entries without metadata, and for
  other entries adds `allocated` once per allocation identity
  `(dev, ino, birth time)` within the selection. This is the scan's own
  attribution rule restricted to the selection, so selecting two hard links
  of one file counts it once even though scan-wide `unique` may attribute it
  elsewhere.
* Sharing is reported separately for what the scan **observed** (other
  paths of a selected file elsewhere in the scan: "also linked from outside
  it"), what the kernel's link count **implies** ("has N more links not
  observed by this scan", with "(perhaps in unread parts)" when the scan is
  incomplete) and what is **uncertain** (link count changed during the scan,
  more paths than links, zero or missing birth time). Entries without metadata are
  counted as "without metadata (size unknown)". Semantics and the decision
  table: [accounting.md](accounting.md#observed-inferred-and-uncertain-sharing).
* None of these figures, nor the unique total, says what removing the
  selection would free: APFS clones, snapshots and purgeable space are
  invisible to a file walk.
* On rescan the selection is carried only where the same path still names
  the same object (see reconciliation).
* **Review remaining** marks the contents of a folder in its place. The
  selection remembers that folder until nothing below it is marked, so
  each new review [repeats its checks](execution.md#read-only-blocker-collection).
* Selecting only changes session state. See [manual Sweep](#manual-sweep)
  for the distinct confirmation and execution steps.

## Terminal safety and signals

* **Ownership.** One `terminal::Session` exists while the explorer owns the
  terminal. It is created on the UI thread (the *owner*), holds a duplicate
  of the descriptor the explorer draws on, and records each terminal change
  (raw mode, alternate screen, hidden cursor, bracketed paste, iTerm2
  overlay) *before* attempting it. Sweep removes its own overlay when the
  broom leaves the screen or before leaving the alternate screen.
  `Session::restore` undoes exactly the recorded changes,
  writing to its own descriptor: it takes no standard-stream lock and never
  writes to a redirected standard error.
* **Restoration lifecycle.** *Active* (changes pending) → *Restoring* (one
  caller claimed restoration and is undoing them) → *Restored* or *Failed*.
  Claiming is not completion: a concurrent caller — the emergency path on a
  second signal included — waits for the claimant's outcome and never
  reports success before the undo sequences are written; a repeated call
  after completion emits nothing. The claim closes the session: an
  initialisation step or a frame that has not started is refused, and one
  already in flight finishes before the undo sequences are written, so
  nothing the explorer writes lands after restoration. Terminal restoration
  waits for other threads for at most one second. Waiting for an outstanding
  manual result happens separately after restoration.
* **Who restores.** `TerminalGuard` (RAII) on return, on every error path,
  while unwinding and after a partially completed initialisation; the panic
  hook only for a panic **on the owner thread** (restore, then the previous
  hook prints the message on the normal screen); `TuiSlot::emergency_restore`
  before a forced exit on a second termination signal. That exit has no
  session left to report for it, so `TuiSlot::on_signal` hands the signal
  listener what the session recorded: the listener prints an unclaimed Sweep
  summary, then each internal error as `sweep: recovered internal error: …`,
  a terminal that could not be restored among them, and exits 130.
  With nothing pending it never touches stderr. Otherwise it gives one
  writer up to one second to deliver the messages. If stderr is blocked,
  the report can be partial or missing and the process still exits 130.
* **Failure classes.**

  | Failure | Terminal | Report |
  |---|---|---|
  | panic in a scanner worker or provider | untouched (the pool catches it; the entry becomes an error in the result) | message kept by the session, printed to stderr as `sweep: recovered internal error: …` after the terminal is restored |
  | panic in the scan driver or the query worker | untouched; the generation fails / the query answers "could not be computed" | same as above |
  | driver or query thread gone (channel disconnected) | untouched; explicit degraded state (below) | status line |
  | panic on the UI thread | restored before the message is printed | panic message, exit 101 |
  | terminal write / draw / input error | restored by the guard | `sweep: …`, exit 1 |
  | initialisation fails part-way | the steps already taken are undone | `sweep: …`, exit 1 |
  | first SIGINT / SIGTERM / SIGHUP | normal teardown | exit 130 |
  | second signal without a pending Sweep report | `emergency_restore` from the signal listener — waits (bounded) for a restoration or terminal operation in progress — then exit | exit 130 |
  | first signal with a pending Sweep report | cancellation and restoration; shutdown waits at most 5 s for the report | real summary, or *Outcome unknown*, on stderr; exit 130 |
  | further signal with a pending Sweep report, or any signal during that wait | `emergency_restore` (bounded), then the handler prints the summary nobody else will print | real summary or *Outcome unknown*; exit 130 at once |
  | second signal while a terminal write is blocked, no pending report | after the bounded wait: attributes restored, no sequence written (it would queue behind the blocked write), *Failed* | exit 130; `reset` may be needed |
  | writing the restore sequences fails | attributes still restored; *Failed*, not retried | `sweep: the terminal may not be fully restored …` after the explorer returns |
  | SIGKILL, SIGSTOP | not recoverable | `reset` / `stty sane` |

  Panic messages of other threads are never written into the interface and
  are never silently discarded: up to 16 messages of at most 2 KiB are kept
  (further ones are counted) and printed once the terminal is restored.
* **Shutdown contract.** Every exit path of `tui::run` (quit, signal, error
  return, UI-thread panic) drops the runtime first, then the input thread,
  then the guard. `Runtime::shutdown` (idempotent, also run by `Drop`)
  cancels and aborts the current scan generation and its follow-up work
  (discovery, volume lookups), invalidates every query, stops the query
  worker, releases the driver's channels and marks the runtime closed so
  late events are ignored. It never joins a thread that may be blocked in a
  kernel call: a cancelled read finishes on the engine's pool and its result
  is discarded. The input thread polls with a 200 ms timeout and normally
  ends before the terminal is restored. If a terminal `read` blocks it, the
  explorer leaves it behind after one second and exits.
  During target discovery, Ctrl+C cancels the current generation's
  [tool probes](targets.md#tool-queries--opt-in---probe) even while the
  explorer stays open. Press `r` to retry with fresh discovery. Quitting
  also cancels the generation. Ordinary process shutdown gives active
  supervisors a shared second to finish after terminal restoration.
  Forced exit bypasses that wait and can leave a tool running.
* **Degraded states.** A disconnected driver or query channel is reported
  once (`Msg::Lost`) and the receiver is replaced, so the loop never spins:
  without a result the phase becomes *Failed* ("the scanner stopped
  unexpectedly"); with a result it stays browsable and `r`/`R` explain that
  rescans are unavailable. Without the query worker, pending queries are
  cleared, lists show the failure and new searches are refused with a
  message.
* Entering the explorer never queries the terminal (no cursor-position
  request), so terminals that do not answer queries work.
* In raw mode Ctrl+C is a key. During manual preparation and execution,
  only press events count for Ctrl+C. Explicit repeat and release events
  are ignored. A terminal sending repeated raw Ctrl+C bytes cannot tell
  Sweep whether the key was held or pressed twice. Signals
  from other processes (SIGINT, SIGTERM, SIGHUP) reach one
  [listener thread](architecture.md#process-signals) through `signal-hook`.
  Repeated instances of one pending signal may coalesce. Distinct numbers
  count separately, even in the same batch. The first delivery ends the
  session with status 130. A second requests emergency
  restoration and forces exit. For a keyboard quit, signal, terminal error
  or unwind after dispatch but before the report frame, the session requests
  a stop, restores the terminal and waits at most 5 seconds
  (`tui::sweep::SHUTDOWN_WAIT`) for a final summary. If none arrives,
  the summary says the outcome is unknown
  and deletion may have occurred; the worker is not joined. Any signal
  during that wait forces the exit at once.
  With standard error redirected
  (`sweep explore ~ 2>errors.log`) the escape sequences still go to the
  terminal and the log receives none (`tests/tui_pty.rs`). Crossterm
  continues to watch SIGWINCH for resizes.
* A key and a resize that arrive together both take effect without further
  input. Crossterm can report the key first. The Sweep confirmation checks
  both the terminal size and a [separate SIGWINCH flag](architecture.md#process-signals)
  before handling a key. A resize [resets the choice](execution.md#confirmation-boundary)
  even if the window has already returned to its original size. The next
  frame then repaints the whole screen, because shrinking drops cells that
  growing back does not restore.
* Not recoverable: SIGKILL and SIGSTOP leave the terminal in raw mode on the
  alternate screen; `reset` or `stty sane` repairs it. Restoration is best
  effort: a write to the terminal can block in the kernel (flow control, a
  stalled pseudoterminal) or fail; the outcome is then *Failed* and
  reported, never claimed as restored. Ctrl+Z is not bound
  (raw mode).
* All names and paths pass through `report::safe`: control, bidi and format
  characters and invalid UTF-8 are quoted and escaped, so distinct names stay
  distinct and nothing in a name can drive the terminal. Truncation is
  width-aware and never splits a wide character. Canonically equivalent
  names (NFC `é` and NFD `e◌́`) are distinct entries that look alike; the
  details panel shows their raw name bytes.

## Testing the explorer

After changing the [brand icons](../assets/brand/README.md), run
`python3 -B assets/brand/tools/inline_broom.py` to rebuild the embedded
PNGs in `assets/tui/`. Run `python3 assets/brand/tools/check.py` to compare
every pixel with the original artwork and check the transparent padding.
The [WezTerm comparison](screens/inline-broom-wezterm.png) shows how the
padding keeps the broom nearly square in a tall 10 × 5 cell area.
The [opacity comparison](screens/inline-broom-opacity.png) shows both
protocols in WezTerm with text backgrounds at 92% opacity. Verify the
overlay separately in iTerm2 on macOS, including after scrolling Help,
resizing below 64 columns and returning to results.

Use `tui::Harness` with the real runtime, `Engine<MemFs>` and ratatui
`TestBackend` for [in-process behavior](../tests/tui.rs). Never enable
`Deps::interactive` there. It could put the developer's terminal in raw mode.
Exercise shutdown with discovery, scans, follow-up work and queries blocked,
stopped driver and query threads, and repeated runtimes. Keep pure Review
and Sweep event cases in [Miri](miri.md) and runtime cases in the sanitizer
gate. A Sweep event case builds its replies and chooses its times, and
needs no runtime, worker or wall clock.
Regenerate screens deliberately with `UPDATE_GOLDEN=1 cargo test --locked --test tui`
and review every changed frame.

The [tree time fixtures](../tests/support/tree_age.rs) compare dates,
contributors and counts against text and JSON with the same scan start.
Inspect the [40×10 Explorer](../tests/golden/tui-tree-40x10.txt),
[Search](../tests/golden/tui-tree-search-40x10.txt),
[age form](../tests/golden/tui-tree-form-40x10.txt) and the Details panel
at [120×14](../tests/golden/tui-tree-details-120x14.txt) and
[120×30](../tests/golden/tui-tree-details-120x30.txt).

[Scope fixtures](../tests/support/scope.rs) check the roots opened on
both platform registries, totals, history, cancellation and stale events.
Compare the [wide](../tests/golden/tui-scope-warning-100x18.txt) and
[narrow](../tests/golden/tui-scope-warning-40x10.txt) confirmations.
On macOS arm64 and Linux run `cargo test --locked --test tui_pty --test probe_pty`.
Use a pseudoterminal and inject panics, writer failures and multiple sessions
by re-executing the test binary with `SWEEP_PTY_CHILD`. Keep fault hooks
out of the product. Verify restoration on exit, including during live
inspection. Only run the ignored bare invocation on an isolated host
(`cargo test --locked --test tui_pty -- --ignored`). It reads system default
targets even with a synthetic home. For confirmed removal follow the
confined release procedure for [macOS](execution.md#production-release-on-a-pseudoterminal)
or [Linux](execution.md#linux-release-on-a-pseudoterminal).

## Performance

Synthetic results built with `ScanBuilder` (`benches/tui.rs`), so the
figures isolate the explorer from scanning.

Apple M2 Max, macOS 26.7.3, rustc 1.100.1, release profile; criterion
medians (`cargo bench --bench tui -- --warm-up-time 1 --measurement-time 3`).
Trees: fan-out 10, depth 4 (11,111 directories) with 8 / 44 / 89 files per
directory; every 50th file is a hard link. Wide: one directory with 100,000
files.

**UI thread** (must stay under one 16 ms frame):

| Operation | 100k | 500k | 1M | wide 100k |
|---|---:|---:|---:|---:|
| Enter a directory and go back (listing build + sort) | 0.52 µs | 1.5 µs | 2.5 µs | 2.21 ms |
| Cursor move + full 200×60 frame (`TestBackend`) | 0.29 ms | 0.54 ms | 0.54 ms | 0.55 ms |
| Details panel focused: scroll down + up + full 200×60 frame | 0.31 ms | 0.51 ms | 0.52 ms | |
| Select + unselect (synchronous totals) | 0.29 µs | 0.28 µs | 0.28 µs | |
| Local filter keystroke (type + delete: 2 listing rebuilds) | | | | 4.29 ms |
| Listing build, by size / name / modified / entries / type | | | | 2.21 / 0.78 / 2.25 / 0.74 / 5.37 ms |
| Listing build, unique measure, by size | | | | 2.19 ms |

**Query worker** (off the UI thread; time until the answer appears):

| Query | 100k | 500k | 1M |
|---|---:|---:|---:|
| Global search, name substring | 0.96 ms | 3.98 ms | 7.65 ms |
| Global search, path substring | 2.30 ms | 11.6 ms | 23.4 ms |
| Largest files (≥ 45 MB) | 0.92 ms | 4.69 ms | 9.84 ms |
| Selection accounting, whole scan selected (link groups come with the result) | 3.02 ms | 20.9 ms | 46.1 ms |

**Rescan** (once per installed result, on the UI thread): carrying a
selection to a new result, every entry kept (the costliest outcome: each
path resolved and its fingerprint compared).

| Selected entries | 100k-entry result | 500k | 1M |
|---|---:|---:|---:|
| 10,000: capture + reconcile / path-only lookup | 2.82 / 2.80 ms | 3.92 / 3.88 ms | 4.94 / 4.92 ms |
| ~100,000: capture + reconcile / path-only lookup | 27.0 / 26.3 ms | 31.5 / 31.1 ms | 38.4 / 36.8 ms |

Identity checks add under 5% to the path resolution the explorer already
did. Selecting 100,000 individual entries and rescanning costs one frame
of 27–38 ms; selections are usually a handful of directories.

**Memory.** The result itself is 10 / 47 / 93 MiB for 100k / 500k / 1M
entries (`ScanResult::memory_usage`, including link groups: 40 bytes per
identity seen under several paths or with `nlink > 1`; 2% of the files
here). The explorer adds one `NodeId` (4 bytes)
per listed row (390 KiB for the 100k-entry directory), per search or
largest-files match, and per selected entry, plus a cursor per visited
directory. The selection keeps a count per distinct ancestor of a marked
entry. Selection-local accounting keeps a transient hash map of the
selection's identities that have a link group.

**Idle.** Release binary in a 160×50 pseudoterminal on a 2,000-entry
fixture, 10 s without input after the scan: 0.000 s CPU (`ps` resolution
10 ms) and 0 bytes written to the terminal. Without a running scan the event
loop blocks in `select!` with no timer.

**Cancellation.** A cancelled generation returns its partial result as soon
as the scanner's coordinator stops (it does not wait for reads blocked in the
kernel; see the cancellation figures in [performance.md](performance.md)).
`cancellation_mid_scan_leaves_a_browsable_partial_result` cancels with a read
blocked at a gate and browses the result.

Every interactive path stays more than 2.5× under the 16 ms frame budget at
1M entries. The slowest per-key UI-thread operation is building a
100,000-row listing sorted by type (5.4 ms): every key ties, so the order
falls back to name-byte comparisons. The once-per-rescan selection carry
exceeds a frame only when tens of thousands of entries are selected
individually.

Interactive operations (navigation, cursor move with a full 200×60 frame,
local filter keystrokes, selection toggles) run on the UI thread; whole-scan
queries run on the query worker, so their time is the delay before results
appear while the interface keeps responding.

When idle (no scan running, no input) the event loop blocks in `select!`
without a timer; the 250 ms tick runs only while a scan is in progress.

## Linux

`sweep explore` and bare `sweep` on an interactive terminal open the same
explorer on Linux, over the [Linux default targets](targets.md#linux) or
the directories you name. All seven views are offered, including Largest
Files (`3`), the artifacts view with Linux labels (`6`) and Cargo Review
(`7`, `p`). The ecosystem filter cycles through the ecosystems that can
occur on Linux. Terminal handling, signals and restoration are the same.

* **Manual Sweep** works as described [above](#manual-sweep), with
  the [Linux protections](execution.md#hard-protections). An interactive
  terminal session installs the Linux removal adapter. Without one, `W`
  leaves the selection and the screen unchanged with the message
  `Sweep unavailable · requires the native Linux explorer and writable local ext4`.
  An entry on another filesystem, on a read-only mount, in a case-folded
  directory or across a mount boundary stops with
  `Requires writable local ext4 without case folding or mount boundaries`.
  A mount root is refused, but an item inside another ext4 mount is
  eligible when its own parent qualifies.
* **Live inspection.** Review prepares, filters, selects and summarizes
  potential Cargo units as on macOS, and `L` in the summary inspects the
  selection with the Linux observers: an identity-verified directory walk,
  the mount table and one bounded `/proc` inventory
  ([Linux qualification](qualification.md#linux)). As on macOS no unit can
  be established; `x` cancels, and a completed rescan retires the result.
* **Help** lists the same Sweep, report and refresh keys as on macOS,
  and its notes name reflinks instead of APFS clones.
* **Diagnostics** (`e`) works as on macOS. *Operation not permitted*
  names a security module (SELinux, AppArmor), a sandbox or another
  system rule instead of privacy controls. An immutable or append-only
  attribute can also cause it. *Automount not entered* lists directories
  sweep did not open because opening them would mount a filesystem
  (`automount_not_triggered`); mount one, then scan its path.
* **Capacity.** Overview and Help show Free now from `statvfs` with the
  [Linux notes](accounting.md#free-now-on-linux-rust): space reserved for
  the superuser is in neither Free now nor Used, user and group quotas are
  not reflected, mounts of one device share space, and Btrfs free space is
  an estimate. There is no estimate for important writes.

`--cross-devices` and `--metadata-backend` are usage errors on Linux, as
for every command.

The pseudoterminal suites (`tests/tui_pty.rs`, `tests/probe_pty.rs`) run on
Linux as on Apple silicon. Linux checks `3`, `4`, `7`, `V`, `L`, `W` and help
on a real terminal, and runs a live inspection of a Cargo unit with the
native observers, then quits and, separately, receives SIGTERM during one. Its capability test names its paths, because bare `sweep`
reads the fixed `/tmp` and `/var/tmp` targets, which no fake `HOME` hides.

## Known limitations

* The first Diagnostics request stores a path and issue per record, plus
  row indices for each matching root and cause. Dense issue sets and many
  nested requested roots cost more memory. A jump uses the usual Explorer
  listing for the destination directory. To time a sparse 100,000-file
  tree and a dense 50,000-issue list, run
  `cargo test --release --locked --lib diagnostics::sparse_and_dense -- --nocapture`.
* Search results are not capped: a query matching most of a 1M-entry scan
  keeps one `NodeId` (4 bytes) per match; only visible rows are rendered.
* The listing of a directory is rebuilt (and re-sorted) when the sort,
  measure or filter changes; it is not cached per combination.
* Unique figures depend on the scan's first-sighting attribution
  ([accounting.md](accounting.md)); the selection-local figure does not.
* The terminal must support the alternate screen and bracketed paste (all
  common macOS and Linux terminal emulators do). Mouse input is not used.
* A result is a snapshot: entries changed after the scan are not reflected
  until `r`. A selection is not revalidated against the filesystem between
  scans.
* Reconciliation compares object identity, not content: a file modified in
  place stays selected. On a filesystem without birth times, sameness cannot
  be established and every selected non-directory is dropped on rescan.
* Sharing figures reflect the link counts the kernel reported during the
  scan; links created or removed afterwards are not seen. A query or scan
  thread blocked in a kernel call cannot be interrupted: shutdown abandons
  it (the process exit reclaims it).
* A panic message from a background thread is kept until the session ends;
  more than 16 are counted, not kept.
* The bare-`sweep` pseudoterminal test reads system default targets and is
  `#[ignore]`d; the decision itself is unit-tested.

## Interactive cleanup review (Task 6)

View **7 Review** prepares a read-only plan on demand over the currently
loaded scan. `p` enters review from ordinary exploration, an artifact source,
or its details. An exact planner observation is focused when one exists;
entering never selects anything, including an enclosing unit of a highlighted
descendant. The ordinary storage selection is independent of review selection.

The first visit waits for the existing classification, then prepares the plan
on the query worker. Other views remain usable. `x` cancels preparation without
publishing a partial plan; `p` retries. Leaving preserves a finished plan and
its selection. Returning does not rebuild it. A failed preparation is explicit,
and an interrupted initial scan requires a new scan before planning.

| Key in Review | Action |
|---|---|
| `v` | Cycle Potential, Selected, Blocked, Unsupported/Excluded, All |
| arrows, `j/k`, paging, `g/G` | Existing navigation conventions |
| `/` | Live path substring filter (ASCII case-insensitive; other bytes exact) |
| `f` / `c` | Edit minimum measured size / clear path, size and diagnostic filters |
| `m`, `s/S` | Measure; cycle priority/size/path/status sorting; reverse |
| Enter, `i/I` | Inspect; toggle details / focus details |
| `[` / `]` in focused details | Previous / next materialized observation |
| `o` | Visit that observation's original location in the scan |
| Space / `-` | Toggle / remove one potential unit from review selection |
| `A` | Atomically add all matching potential units, including offscreen rows |
| `U` | Clear the entire review selection (asks first) |
| `D` | Full-plan diagnostics; Enter opens the corresponding observations |
| `V` | Scrollable summary of every selected unit, including hidden units |
| `L` / `x` in the summary | [Inspect the full selection live](#inspecting-a-cleanup-selection) / cancel inspection |
| `x` / `p` | Cancel preparation / prepare or retry preparation or a failed candidate list |
| Esc | Leave input/details/summary, then return to the originating workspace |

Blocked, unsupported and excluded rows cannot be selected. Space and `-` act
on the visible highlighted row. A refresh can keep its previous rows visible and
interactive when the filters and row membership still match. In the **Selected**
category, changing the selection requires a new list. `A` waits for the
current list, then adds all matching potential units, including offscreen rows.

A failed list refresh leaves the Review selection and its current accounting in
place. The failure replaces the candidate rows. Press `p` to retry the list
against the prepared plan. The hidden count refers to the current selection
and presented list. It shows “updating” during a refresh and “unavailable”
when there is no current count or the candidate list is hidden. Text and paste
in filter inputs never trigger
commands.

Ordinary details and Review details keep separate focus and scroll positions.
Esc returns to the originating view. Existing navigation reconciliation sets
its position. Details resume only if the current highlight resolves to the
previously inspected path and the terminal can display them. A fallback row,
an empty list, or a pending query closes details and returns focus to the list.
Later query results leave details closed. A retained inspection adapts to the
current terminal size and starts at the top after successful replacement.
Tab, Shift+Tab, and the numbered view keys keep their usual
destinations outside text entry and confirmations. The note about overlapping diagnostic reasons
uses one body row, so diagnostic pages hold one fewer item than candidate pages.
Details scroll within their border, and the selected-unit summary scrolls
through the full Review body.

The default list focuses on potential Cargo whole-artifact units. Full-plan
counts remain visible. The All list shares the CLI's priority: potential,
blocked profile units, excluded profile units, other policy-backed observations.
Size thresholds cannot hide uncertain observations as though their size were
known. Competing observations have no authoritative consolidated measurement;
their individual measurements and restrictions remain inspectable.

Rows reserve space for the project path before showing the profile and
file allocation estimate. Visible rows share one layout: a field appears
on every row or none, and a narrow list drops column padding on every row
together. Long paths keep their ending, including the project name before
`target` when space permits. Press Enter for the full path and estimate
details.

Details use the planner's assessment and qualifications: classification and
provenance, policy evidence and release applicability, scope, effects, impacts,
requirements and uncertainty. Native capability is neither implementation nor
authorization. The summary is a review record on screen, with no execution key
or confirmation of an operation. The READ-ONLY indicator remains visible.

Selection changes clear the previous aggregate immediately. "Calculating",
available figures and failures are distinct. The worker calls the planner's
selection-local accounting: selecting both sides of a shared allocation can
increase the estimate beyond the sum of the individual-unit estimates. Unknown
bounds are distinct from zero. Surviving, unobserved and indeterminate sharing
remain separate. Physical release is unknown (clones, snapshots and filesystem
metadata), and live requirements remain outstanding.

### Rescan behavior

Either a storage selection or a Review selection prompts for confirmation
before a replacement scan. Review reports progress, cancellation in progress,
and whether the replacement completed, was cancelled, or failed. While the
rescan runs, Review continues to show observations from the original scan.

A successful rescan clears the prepared Review plan, candidate handles, Review
selection, estimates, and pending jobs. Ordinary storage selections are
reconciled by object identity at the same path. Cancellation or failure keeps
the original scan, both selections, valid Review accounting, and valid
ordinary inspection and scroll state. The same rule
holds when cancellation races with finalization or completion. A cancelled
initial scan can still yield a browsable partial result.

Representative synthetic renders: `tests/golden/tui-review-120x30.txt`,
`tui-review-diagnostics-120x30.txt`, `tui-review-details-40x10.txt`,
`tui-review-list-failed-120x30.txt`, and `tui-review-rescan-confirm-40x10.txt`.

```text
 sweep READ-ONLY  1  2  3  4  5  6  Review                                                    allocated · sort priority
 READ-ONLY REVIEW · Potential · allocated · priority
 Potential 2 · blocked 1 · excluded 0 · unsupported 0
  potential         6.1 KB cargo-build-output   file allocation estimate up to 4.1 KB /r/a/target
  potential         5.1 KB cargo-build-output   file allocation estimate up to 3.1 KB /r/b/target
0 selected · 0 hidden · estimated file allocation: up to 0 B
 ↑↓ move  Enter inspect  Space select  A add matching  v category  / path  f minimum  D diagnostics  ? help  Esc back
```

## Inspecting a cleanup selection

In Review (`7`), select potential units and press `V` for the summary.
Press `L` to inspect the whole selection, including filtered-out units.
The summary shows filesystem and process progress. Press `x` to request
cancellation, scroll to examine each unit and its requirements, or press
`Esc` to return. A new `L` supersedes pending work. Opening Review,
navigating, selecting and filtering never initiate native inspection.

The interval, process coverage, individual findings and outstanding
requirements appear above the snapshot assessment. Review compares
[current locations and sources](qualification.md#registry-comparison) and
[relevant roots and aliases](qualification.md#root-context-equivalence).
Known process use can block a unit. Quiet coverage leaves writer absence
indeterminate. Each check names its
source. Scroll through representative paths, repeated observations omitted
from the display, coverage gaps and independent contradictions. The initial
and final mount tables are labelled separately. A drift finding calls for a
new scan and plan. Review keeps failed and blocked candidates
selected. A selection change or rescan makes previous observations
historical. A successfully installed scan clears the review.
The worker releases its descriptors independently of the terminal.
See [qualification](qualification.md) and the [rendered findings fixture](../tests/golden/tui-review-live-findings-120x30.txt).
