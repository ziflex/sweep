# APP.0 fixture results

See the [study](README.md) for scope, measurement definitions and limitations.

## macOS

| Case | Expected Atlas result | Observed payloads · reads | Decision | Evidence or gap | Scan coverage |
|---|---|---|---|---|---|
| one | one visible | 2 · 2 | one visible | org.example.Atlas XML | complete |
| other-writer | one visible | 2 · 2 | one visible | org.example.Atlas XML | complete |
| duplicate | two paths | 3 · 3 | two paths | org.example.Atlas XML, org.example.Atlas binary | complete |
| namesake | one visible | 3 · 3 | one visible | org.example.Atlas XML, org.other.Atlas binary | complete |
| absent | none here | 1 · 1 | none here | no Atlas record | complete |
| elsewhere | none here | 1 · 1 | none here | no Atlas record | complete |
| denied | incomplete | 1 · 1 | incomplete | no Atlas record | /Applications |
| lost-root | one visible | 2 · 2 | one visible | org.example.Atlas binary | /Applications |
| restored | one visible | 2 · 2 | one visible | org.example.Atlas XML | complete |
| partial | one visible | 2 · 2 | one visible | org.example.Atlas XML | /Applications/Atlas.app/Contents/Resources, /home/Library/Caches/org.example.Atlas/tiles |
| conflict | one visible | 2 · 3 | one visible | org.example.Atlas XML, installer, cask | complete |
| missing | unresolved | 1 · 1 | unresolved | missing | complete |
| malformed | unresolved | 1 · 2 | unresolved | invalid plist | complete |
| oversized | unresolved | 1 · 1 | unresolved | oversized | complete |
| changed | unresolved | 1 · 1 | unresolved | changed | complete |
| fifo | unresolved | 1 · 1 | unresolved | wrong kind | complete |
| symlink | unresolved | 1 · 1 | unresolved | wrong kind | complete |
| escape | unresolved | 1 · 2 | unresolved | invalid plist | complete |
| missing-target | unknown size | 1 · 2 | unknown size | org.example.Atlas XML, no measured main file | complete |
| suffix | one visible | 2 · 2 | one visible | org.example.Atlas XML, missing | complete |
| system | one visible | 3 · 3 | one visible | org.example.Atlas XML, org.example.Clock XML, system scope | complete |

### Identifier candidates

| History | True links | Correct | Missed | False | Paths with no candidate |
|---|---:|---:|---:|---:|---:|
| one | 8 | 5 | 3 | 0 | 3 |
| other-writer | 7 | 4 | 3 | 1 | 3 |

| Observed path in the first fixture | Scope or identifier hint | Logical B | Allocated B |
|---|---|---:|---:|
| `/Applications/Atlas.app` | bundle subtree | 10952 | 28672 |
| `/home/Applications/Beacon.app` | bundle subtree | 12800 | 20480 |
| `/home/Library/Application Support/org.example.Atlas` | Application Support · org.example.Atlas | 10272 | 16384 |
| `/home/Library/Caches/Atlas-old` | Caches · unassigned | 443 | 4096 |
| `/home/Library/Caches/org.example.Atlas` | Caches · org.example.Atlas | 5364 | 12288 |
| `/home/Library/Caches/org.example.Beacon` | Caches · org.example.Beacon | 325 | 4096 |
| `/home/Library/Containers/org.example.Atlas` | Containers · org.example.Atlas | 961 | 4096 |
| `/home/Library/Group Containers/EXAMPLETEA.Suite` | Group Containers · unassigned | 559 | 4096 |
| `/home/Library/Logs/org.example.Atlas` | Logs · unassigned | 755 | 4096 |
| `/home/Library/Preferences/org.example.Atlas.plist` | Preferences · org.example.Atlas | 563 | 4096 |

### Accounting

| Scope | Entries | Logical B | Allocated B | Unique B |
|---|---:|---:|---:|---:|
| all roots | 47 | 43954 | 102400 | 98304 |
| cache | 4 | 5364 | 12288 | 12288 |
| combined | 9 | 16195 | 32768 | 28672 |

Cache unique in the full scan was 8192 B.

### Paired cost

| Extra files | Entries | Allocated B | Scan ms (base / plus) | Scan peak MiB (base / plus) | Decode + bridge ms | Helper ms | Within helper ms | Helper peak MiB | Reads / B | Full plus ms |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 0 | 47 | 102400 | 9.850 / 9.932 | 8.508 / 8.539 | 0.995 | 31.114 | 0.347 | 16.984 | 2 / 653 | 42.129 |
| 3000 | 3077 | 12390400 | 16.768 / 17.275 | 9.320 / 9.297 | 46.112 | 40.715 | 2.113 | 19.516 | 2 / 653 | 104.608 |

## Linux

| Case | Expected Atlas result | Observed payloads · reads | Decision | Evidence or gap | Scan coverage |
|---|---|---|---|---|---|
| one | one visible | 2 · 3 | one visible | org.example.Atlas first | complete |
| other-writer | one visible | 2 · 3 | one visible | org.example.Atlas first | complete |
| duplicate | two paths | 3 · 5 | two paths | org.example.Atlas first, org.example.Atlas shadowed | complete |
| namesake | one visible | 3 · 5 | one visible | org.other.Atlas first, org.example.Atlas first | complete |
| absent | none here | 1 · 1 | none here | no Atlas record | complete |
| elsewhere | none here | 1 · 1 | none here | no Atlas record | complete |
| denied | incomplete | 1 · 1 | incomplete | no Atlas record | /opt, /usr/share/applications |
| lost-root | one visible | 3 · 4 | one visible | org.example.Atlas first | /usr/share/applications |
| restored | one visible | 2 · 3 | one visible | org.example.Atlas first | complete |
| partial | one visible | 2 · 3 | one visible | org.example.Atlas first | /home/.cache/org.example.Atlas/tiles |
| conflict | one visible | 2 · 4 | one visible | org.example.Atlas first, dpkg, flatpak, snap | complete |
| missing | unresolved | 2 · 2 | unresolved | image only | complete |
| malformed | unresolved | 2 · 3 | unresolved | invalid desktop | complete |
| oversized | unresolved | 2 · 2 | unresolved | oversized | complete |
| changed | unresolved | 2 · 2 | unresolved | changed | complete |
| fifo | unresolved | 2 · 2 | unresolved | wrong kind | complete |
| symlink | unresolved | 2 · 2 | unresolved | wrong kind | complete |
| escape | unknown size | 2 · 3 | unknown size | org.example.Atlas first, no bound target | complete |
| missing-target | unknown size | 1 · 2 | unknown size | org.example.Atlas first, no bound target | complete |
| two-refs | one visible | 2 · 4 | one visible | org.example.Atlas.Edit first, org.example.Atlas first | complete |
| hidden | masked | 2 · 4 | masked | org.example.Atlas hidden, org.example.Atlas shadowed | complete |
| priority | unknown size | 2 · 4 | unknown size | org.example.Atlas first, org.example.Atlas shadowed, no bound target | complete |
| complex | unknown size | 2 · 3 | unknown size | org.example.Atlas first, no bound target | complete |
| bad-image | unknown size | 1 · 3 | unknown size | org.example.Atlas first, no type 2 marker, no bound target | complete |
| override | one visible | 2 · 3 | one visible | org.example.Atlas first | complete |
| relative | one visible | 2 · 3 | one visible | org.example.Atlas first | complete |

### Identifier candidates

| History | True links | Correct | Missed | False | Paths with no candidate |
|---|---:|---:|---:|---:|---:|
| one | 8 | 1 | 7 | 0 | 7 |
| other-writer | 7 | 0 | 7 | 1 | 7 |

| Observed path in the first fixture | Scope or identifier hint | Logical B | Allocated B |
|---|---|---:|---:|
| `/home/bin/beacon` | target file | 12289 | 16384 |
| `/opt/Atlas.AppImage` | image candidate | 8193 | 12288 |
| `/home/.cache/Atlas-old` | cache · unassigned | 4443 | 8192 |
| `/home/.cache/org.example.Atlas` | cache · unassigned | 13332 | 20480 |
| `/home/.cache/org.example.Beacon` | cache · unassigned | 4325 | 8192 |
| `/home/.config/org.example.Atlas` | config · unassigned | 4659 | 8192 |
| `/home/.local/share/EXAMPLETEA.Suite` | data · unassigned | 4559 | 8192 |
| `/home/.local/share/org.example.Atlas` | data · unassigned | 14240 | 20480 |
| `/home/.local/state/org.example.Atlas` | state · unassigned | 4755 | 8192 |
| `/home/.var/app/org.example.Atlas/cache` | flatpak cache · org.example.Atlas | 4865 | 8192 |

### Accounting

| Scope | Entries | Logical B | Allocated B | Unique B |
|---|---:|---:|---:|---:|
| all roots | 34 | 120913 | 172032 | 167936 |
| cache | 4 | 13332 | 20480 | 20480 |
| combined | 9 | 32131 | 49152 | 45056 |

Cache unique in the full scan was 20480 B.

### Paired cost

| Extra files | Entries | Allocated B | Scan ms (base / plus) | Scan peak MiB (base / plus) | Decode + bridge ms | Helper ms | Within helper ms | Helper peak MiB | Reads / B | Full plus ms |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 0 | 34 | 172032 | 2.099 / 1.852 | 11.021 / 10.996 | 0.510 | 13.938 | 0.177 | 12.949 | 3 / 208 | 16.363 |
| 3000 | 3064 | 12582912 | 6.270 / 5.902 | 11.365 / 11.371 | 32.575 | 19.738 | 1.650 | 14.287 | 3 / 208 | 58.380 |
