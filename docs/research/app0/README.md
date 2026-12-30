# APP.0 · Which installation uses this space?

**Start with a read-only list of measured paths.** On macOS, compare
application bundles. On Linux, compare individual files and show unresolved
launchers separately. Neither platform supplied evidence that a particular
copy owns the user's data.

## What to show in [APP.1](https://github.com/ziflex/sweep/issues/152)

| Platform | Smallest useful row | When to withhold the application size |
|---|---|---|
| macOS | **Atlas · 28,672 B allocated** · `/Applications/Atlas.app` · `org.example.Atlas` from XML `Contents/Info.plist` · bundle complete · manager unknown | Require a top-level bundle in the chosen Applications roots, `APPL` metadata, a usable ID and the declared main file under `Contents/MacOS`. If binding fails, show the observed folder separately. A suffix alone earns no app row. |
| Linux | **Atlas · 12,288 B allocated to the file** · `/opt/Atlas.AppImage` · literal target of `org.example.Atlas.desktop` · type 2 marker · manager unknown | A launcher can outlive its target. Show **Installation size unknown — target missing or outside the checked files**. Never substitute the 92-byte desktop entry. Even a measured executable may be a wrapper or one part of a package. |

These are proposed rows from **generated, inert examples**. The existing
Sweep release measured the paths. A separate research helper read the
metadata. No installed inventory, working app, complete package, or
standalone installation method was verified. The first implementation
needs the [metadata checks](#what-would-have-to-change) below.

1. Let the person opt in and review the locations about to be examined.
   On macOS start with system-wide `/Applications` and the user's
   `Applications`. Keep the OS tree separate. On Linux start with selected
   XDG desktop entry directories and explicitly chosen file locations.
   Cover direct children first. Explain which sources are outside that scope.
2. Sort measured rows by per-path allocated bytes, with a stable path
   tie-break. Label partial rows **at least** and keep unknowns out of
   numeric comparisons. Show the path, source, supporting record,
   competing references and inaccessible locations in Details. Open the
   same entry in Explorer. The list is incomplete whenever a relevant
   source is inaccessible or unsupported.
3. Keep external data separate and initially unselected. Include a reason
   next to any candidate. Never add it to an installation total. Preserve
   the prior view on cancellation and discard old associations on a
   successful rescan. The study makes no change to startup or Explorer.

## What survived the controls

### Which copy?

On macOS the 8,193-byte Atlas main file, its helper, resources, metadata
and directory entries together measured **10,952 logical B and 28,672
allocated B**. The nested helper stayed inside the parent. Beacon's binary
plist identified `org.example.Beacon` in `/home/Applications/Beacon.app`
(12,800 logical B, 20,480 allocated B). Sorting on file length alone would
reverse the disk-usage order. A second Atlas, `/home/Applications/Renamed.app`,
kept its ID and measured 32,768 allocated B. In a different run the same
display name carried `org.other.Atlas`. Keep both paths in both cases.

On Linux the two launchers in `two-refs` pointed to **one** 8,193-byte
file. In `duplicate`, the user entry took precedence over a system entry
with the same desktop ID. Both files still existed. The user entry named
`/home/bin/Renamed.AppImage` (24,577 logical B, 28,672 allocated B) and the
shadowed entry named the original. Show each independently observed file
once. Retain the shadowed record as evidence of a claim, never as a second
active launcher. An identical desktop ID cannot authenticate two copies
of the same software. Beacon's user entry named `/home/bin/beacon`
(12,289 logical B, 16,384 allocated B). That gives the size of the target
file only. `NoDisplay` concerns menu visibility.

`Hidden=true` masked a lower entry without changing either payload. A stale
higher-priority target did not justify substituting the lower one. A bare
command with field codes and an out-of-scope absolute path both left the
launcher unresolved. In `bad-image` the candidate file was **0 B** and
lacked the header. Its application size was **unknown**. The positive
fixture also demonstrates a limit. Eleven bytes of format metadata can
match even when the rest of the required image structure is absent.

### Which data?

The [observed paths and sizes](results.md) include the cache, profile,
preferences or config, logs or state, a suite, a second cache, a lookalike
and a container example per platform. The two apps have **eight true
relationships across eight paths** in the first fixture. The suite counts
twice as a relationship and once as storage. `Atlas-old` has none.

- **macOS** gave five plausible ID hints among eight true relationships
  (two caches, Application Support, preferences and a container). The three
  misses were the log and both suite relationships. The log name says
  little about its writer. The group directory lacks verified membership.
  The second Atlas did not change these hints or identify a particular
  writer.
- **Linux** gave one hint among eight true relationships. The Flatpak
  namespace suggested an ID. Nothing linked that container to the
  AppImage-like file. Generic XDG cache, configuration, data and state roots
  supplied categories only. Absolute overrides redirected all four,
  including the user launcher directory. Relative overrides gave the same
  observations as defaults. No app-specific rule supported the generic
  subdirectory names, even when they matched a desktop ID.

The first fixture gave **0 false hints out of 5 on macOS and 0 out of 1
on Linux**. The method abstained on 3/8 and 7/8 paths respectively. In
`other-writer` only the off-tree answer changed. An unrelated writer had
populated the exact Atlas cache path on macOS or the Flatpak cache path on
Linux. Identical observations produced identical hints, now **1 false out
of 5** and **1 false out of 1**. Of seven true links in that history,
macOS found four and missed three. Linux missed all seven. These counts
apply only to the synthetic histories.

**Zero exclusive ownership claims** were made across all 47 cases. The
method abstains on exclusivity by construction. No test of writer identity
was available.

### What could Sweep check?

- **Absent and elsewhere were indistinguishable.** Both left the same
  data, scan accounting and records on each OS. Say “No matching
  installation found in the locations checked.” A moved copy, another
  account or an unmounted volume can produce this observation.
- **Denied** gave the same visible installations as absent, with explicit
  permission failures. The answer becomes “Could not check all selected
  locations.” Restored access reproduced the initial results. With two
  copies and one unavailable root, one Atlas reference survived on each
  OS. Linux could still measure the other file without that reference.
- **Partial** measurements still help. Denying the Mac resource directory
  left at least 24,576 B allocated to the bundle. Denying the nested cache
  directory left at least 4,096 B for that cache on APFS and 12,288 B on
  ext4. A complete traversal can still leave identity unresolved when
  metadata is unusable.
- **Management stayed unknown or disputed.** The [source comparison](sources.md)
  separates system locations, Installer and Homebrew evidence, Debian
  packages, Flatpak and Snap. Conflicting synthetic records retained every
  claim. An absent record proves nothing about standalone status.

### How much space?

The cache, its nested tiles, the profile and the suite measured together
gave **32,768 B per path and 28,672 B unique on APFS**, **49,152 B per
path and 45,056 B unique on ext4**. Both totals already collapse overlapping
roots. A 137-byte file had two hard-linked names and one 4,096-byte
allocation. On APFS the cache contributed 8,192 unique B to the full scan
but had 12,288 unique B on its own. Recompute [unique bytes within the
selection](../../accounting.md#selection-accounting-explorer). Adding
scan-wide unique subtotals can understate a subset.

The shared suite used its own file. Two apps using one
directory and two names referring to one allocation are different facts.
Neither identifies what would be freed. Preserve unknown metadata, weak
identities, other links, filesystem boundaries and possible clone or
snapshot sharing.

## What would have to change?

Use bounded, cancellable **discovery** for reading selected records and
record their provenance, coverage, supported fields and binding. The
[configuration reader](../../targets.md#configuration-read-contract)
already limits verified regular files to 1 MiB and requires UTF-8. The
binary Beacon plist failed UTF-8 on every Mac case. A separately reviewed
bounded byte reader and format parser would need equivalent descriptor,
identity, mount, size, change and cancellation checks, plus structural
limits. Until then label unsupported binary metadata explicitly. The same
constraint applies to an image header. Do not loosen the text reader.

Join evidence to a single [scan identity](../../architecture.md#scan-identity)
and verified [namespace entries](../../architecture.md#three-identities).
Reject stale or conflicting bindings. Keep [classification](../../classification.md#typed-evidence)
pure. Use observed kinds, roots and completeness in memory. A metadata
string must never cause a scan, path expansion or command execution.
Rendering and sorting use prepared rows. The helper demonstrates the
decision on stable fixtures. JSON cannot carry Sweep's process-local
scan identity or prove such a live binding.

The [paired measurements](results.md#paired-cost) add two metadata reads
(653 B) on macOS and three (208 B) on [Linux](results.md#paired-cost-1).
Adding 3,000 unrelated files left those counts unchanged. In-memory matching
and bounded reads inside Python took a median 0.40 to 2.14 ms on macOS
and 0.18 to 1.66 ms on Linux across the two shapes. JSON transfer and
helper startup cost more. This supports narrowing the lookup. It cannot
predict integrated startup latency or memory use.

## Decisions for later work

| Issue | Evidence worth showing | Exclude for now | Smallest remaining test |
|---|---|---|---|
| [APP.2 · Caches](https://github.com/ziflex/sweep/issues/153) | A measured Library cache with a matching bundle ID, or a Flatpak cache under its own ID, as a candidate | Generic XDG suffixes, namesakes, shared caches, automatic marks and any claim of safe regeneration | Pin one real app's cache rule per OS. Compare two caches, a profile, a same-name neighbour and a shared cache under a redirected root. Verify exact selection and zero effects during inspection. |
| [APP.3 · Persistent data](https://github.com/ziflex/sweep/issues/154) | Separate support data, preferences and container hints. Label XDG roles. Profiles may contain user work. | Log-content searches, guessed group membership, copy-specific attribution and combined exclusive totals | Use two known group members and one nonmember on macOS, plus a documented XDG layout with and without overrides. Compare the same selection after denial and rescan. |
| [APP.4 · Standalone removal](https://github.com/ziflex/sweep/issues/155) | **No eligible form established on either OS.** Keep measured files available for inspection. | System, managed, conflicting and unknown installs, services, extensions and inferred standalone copies | First test a positive, current distribution record bound to an exact self-contained payload against a managed twin, replacement and dropped receipt. Withhold the workflow unless live revalidation distinguishes them. |
| [APP.5 · Possible leftovers](https://github.com/ziflex/sweep/issues/156) | Scope-qualified no-match for an independently supported data rule after a complete selected search | Uninstallation or disposability claims, ambiguous IDs, unreadable roots, unresolved launchers and suite data | Repeat the absent, moved, denied and restored sequence through real rescan and cancellation, including a stale launcher. Require identical explanations for identical evidence. |

Only [manual Sweep](../../execution.md#confirmation-boundary) can act on
ordinary marks with its existing one-shot confirmation, live checks,
receipts and mandatory refresh. This study creates no marks or authority.

[APP.0 #151](https://github.com/ziflex/sweep/issues/151) is research for
[the application roadmap #150](https://github.com/ziflex/sweep/issues/150).
See [versions and sources](sources.md), [native cases and cost](results.md)
and [isolation, raw data and replay](replay.md).
