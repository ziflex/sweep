## Sweep performance · macOS 15 arm64

`55759db3658d` · 2027-01-02T14:08:35+00:00 · Apple M1 (Virtual) (3 CPUs) · rustc 1.100.1 (20ddd0171 2026-11-25)

175 measured, 175 compared, **1 possible slowdowns**. Build and discovery took 202.32 s, measurements took 275.16 s.

Recent matching main runs (oldest first) — `939d0f93e192` (2026-12-25), `3aa2279323ea` (2026-12-27), `5b6734ba0d96` (2026-12-27), `55759db3658d` (2026-12-31), `55759db3658d` (2027-01-01)

### Review these changes

- engine/workers/16 +131.5% (12.58 ms → 29.12 ms)

Lower is faster. Review increases of at least 15% that clear the uncertainty and historical variability checks. Timing is advisory.

| Benchmark | Median | Reference | Change | Evidence | Prior medians, oldest first |
|---|---:|---:|---:|---|---|
| `classify/100k/analysis` | 14.18 ms | 11.76 ms | +20.6% | 2 runs | — → — → — → 13.36 ms → 10.15 ms |
| `classify/100k/cancel_before_start` | 22.59 µs | 28.07 µs | -19.5% | 2 runs | — → — → — → 31.98 µs → 24.16 µs |
| `classify/100k/classify` | 4.62 ms | 3.987 ms | +15.9% | 2 runs | — → — → — → 4.739 ms → 3.235 ms |
| `classify/100k/contributors_inferred` | 11.39 µs | 11.19 µs | +1.8% | 2 runs | — → — → — → 12.87 µs → 9.504 µs |
| `classify/100k/effective_lookup_x1000` | 104.8 µs | 116.5 µs | -10.1% | 2 runs | — → — → — → 130.3 µs → 102.7 µs |
| `classify/100k/grouped_report` | 3.121 µs | 3.298 µs | -5.3% | 2 runs | — → — → — → 3.615 µs → 2.98 µs |
| `classify/100k/grouped_report_filtered` | 4.784 µs | 4.756 µs | +0.6% | 2 runs | — → — → — → 5.491 µs → 4.021 µs |
| `classify/100k/summary` | 4.492 ms | 3.795 ms | +18.4% | 2 runs | — → — → — → 4.58 ms → 3.01 ms |
| `classify/400k/analysis` | 75.41 ms | 63.4 ms | +19.0% | 2 runs | — → — → — → 70.31 ms → 56.48 ms |
| `classify/400k/cancel_before_start` | 25.59 µs | 32.14 µs | -20.4% | 2 runs | — → — → — → 30.49 µs → 33.8 µs |
| `classify/400k/classify` | 14.64 ms | 18.34 ms | -20.2% | 2 runs | — → — → — → 22.63 ms → 14.04 ms |
| `classify/400k/contributors_inferred` | 61.07 µs | 60.27 µs | +1.3% | 2 runs | — → — → — → 66.13 µs → 54.42 µs |
| `classify/400k/effective_lookup_x1000` | 196.5 µs | 183.5 µs | +7.1% | 2 runs | — → — → — → 169.2 µs → 197.7 µs |
| `classify/400k/grouped_report` | 9.171 µs | 10.41 µs | -11.9% | 2 runs | — → — → — → 11.85 µs → 8.975 µs |
| `classify/400k/grouped_report_filtered` | 13.6 µs | 14.09 µs | -3.5% | 2 runs | — → — → — → 14.82 µs → 13.37 µs |
| `classify/400k/summary` | 24.6 ms | 23.58 ms | +4.3% | 2 runs | — → — → — → 27.76 ms → 19.4 ms |
| `classify/800k/analysis` | 113.2 ms | 138.2 ms | -18.1% | 2 runs | — → — → — → 137.1 ms → 139.3 ms |
| `classify/800k/cancel_before_start` | 22.47 µs | 26.36 µs | -14.7% | 2 runs | — → — → — → 26.07 µs → 26.64 µs |
| `classify/800k/classify` | 33.54 ms | 39.54 ms | -15.2% | 2 runs | — → — → — → 38.76 ms → 40.32 ms |
| `classify/800k/contributors_inferred` | 126.8 µs | 189.6 µs | -33.1% | 2 runs | — → — → — → 203.7 µs → 175.6 µs |
| `classify/800k/effective_lookup_x1000` | 160.8 µs | 189.3 µs | -15.0% | 2 runs | — → — → — → 187.4 µs → 191.1 µs |
| `classify/800k/grouped_report` | 24.31 µs | 31.59 µs | -23.0% | 2 runs | — → — → — → 30.39 µs → 32.79 µs |
| `classify/800k/grouped_report_filtered` | 37.24 µs | 44.59 µs | -16.5% | 2 runs | — → — → — → 44.76 µs → 44.42 µs |
| `classify/800k/summary` | 48.12 ms | 57 ms | -15.6% | 2 runs | — → — → — → 57.28 ms → 56.72 ms |
| `classify/explorer/artifacts_regroup` | 27.26 µs | 28.53 µs | -4.5% | 2 runs | — → — → — → 28.15 µs → 28.91 µs |
| `classify/explorer/artifacts_unclassified_toggle` | 15.02 µs | 14.35 µs | +4.7% | 2 runs | — → — → — → 13.71 µs → 14.98 µs |
| `classify/explorer/artifacts_view_frame_200x60` | 222.5 µs | 229.5 µs | -3.1% | 2 runs | — → — → — → 249.8 µs → 209.2 µs |
| `classify/explorer/explorer_frame_with_labels_200x60` | 267.1 µs | 324.6 µs | -17.7% | 2 runs | — → — → — → 297.4 µs → 351.8 µs |
| `classify/explorer/listing_ecosystem_filter` | 918.8 µs | 901.6 µs | +1.9% | 2 runs | — → — → — → 909.5 µs → 893.6 µs |
| `classify/explorer/listing_no_label_filter` | 134.7 µs | 141.3 µs | -4.7% | 2 runs | — → — → — → 126 µs → 156.5 µs |
| `classify/explorer/listing_unclassified_filter` | 778.1 µs | 981.4 µs | -20.7% | 2 runs | — → — → — → 991.8 µs → 971.1 µs |
| `classify/locations/broad_home` | 457.9 µs | 590.1 µs | -22.4% | 2 runs | — → — → — → 632.3 µs → 547.9 µs |
| `classify/locations/narrow_dir_root` | 30.86 µs | 33.83 µs | -8.8% | 2 runs | — → — → — → 39.21 µs → 28.44 µs |
| `classify/locations/narrow_file_root` | 30.2 µs | 36.56 µs | -17.4% | 2 runs | — → — → — → 37.17 µs → 35.94 µs |
| `classify/locations/overlapping_roots` | 1.822 ms | 2.03 ms | -10.2% | 2 runs | — → — → — → 2.338 ms → 1.722 ms |
| `classify/locations/wildcard_var_folders` | 2.439 ms | 2.66 ms | -8.3% | 2 runs | — → — → — → 2.953 ms → 2.367 ms |
| `classify/nested/analysis` | 46.03 ms | 51.11 ms | -9.9% | 2 runs | — → — → — → 52.19 ms → 50.03 ms |
| `classify/nested/classify` | 7.053 ms | 7.069 ms | -0.2% | 2 runs | — → — → — → 7.076 ms → 7.063 ms |
| `classify/nested/contributors_inferred` | 429.8 µs | 695.4 µs | -38.2% | 2 runs | — → — → — → 681.7 µs → 709.2 µs |
| `classify/nested/grouped_report_filtered_by_confidence` | 225.6 µs | 285.9 µs | -21.1% | 2 runs | — → — → — → 296.5 µs → 275.3 µs |
| `classify/nested/grouped_report_filtered_by_ecosystem` | 247.9 µs | 268.2 µs | -7.6% | 2 runs | — → — → — → 267.7 µs → 268.8 µs |
| `classify/nested/grouped_report_filtered_by_kind` | 250.6 µs | 281.7 µs | -11.0% | 2 runs | — → — → — → 290.6 µs → 272.9 µs |
| `classify/nested/grouped_report_filtered_by_location` | 248.5 µs | 297.8 µs | -16.6% | 2 runs | — → — → — → 298.4 µs → 297.1 µs |
| `classify/nested/summary` | 22.67 ms | 26.09 ms | -13.1% | 2 runs | — → — → — → 29.59 ms → 22.58 ms |
| `classify/wide/child_tags` | 54.2 µs | 63.44 µs | -14.6% | 2 runs | — → — → — → 60.04 µs → 66.84 µs |
| `classify/wide/classify` | 161.2 µs | 239.1 µs | -32.6% | 2 runs | — → — → — → 208.7 µs → 269.5 µs |
| `darwin_scan/Bulk/1` | 27.43 ms | 27.96 ms | -1.9% | 5 runs | 27.96 ms → 33.24 ms → 30.56 ms → 21.29 ms → 21.59 ms |
| `darwin_scan/Bulk/8` | 11.03 ms | 19.56 ms | -43.6% | 5 runs | 19.56 ms → 20.27 ms → 31.39 ms → 6.28 ms → 6.127 ms |
| `darwin_scan/Fstatat/1` | 39.73 ms | 33.26 ms | +19.4% | 5 runs | 42.08 ms → 37.28 ms → 33.26 ms → 26.11 ms → 27.29 ms |
| `darwin_scan/Fstatat/8` | 18.39 ms | 16.58 ms | +10.9% | 5 runs | 23.08 ms → 16.58 ms → 34.83 ms → 13.09 ms → 14.43 ms |
| `engine/workers/1` | 4.978 ms | 15.29 ms | -67.4% | 5 runs | 15.29 ms → 35.4 ms → 16.43 ms → 5.239 ms → 8.341 ms |
| `engine/workers/16` | 29.12 ms | 12.58 ms | +131.5% | **Check slowdown** | 12.58 ms → 14.96 ms → 15.05 ms → 8.598 ms → 7.826 ms |
| `engine/workers/4` | 12.34 ms | 13.98 ms | -11.7% | 5 runs | 13.98 ms → 14.17 ms → 26.46 ms → 8.554 ms → 8.149 ms |
| `finalize/files_top50` | 4.848 ms | 5.108 ms | -5.1% | 5 runs | 4.74 ms → 4.558 ms → 6.511 ms → 5.108 ms → 5.268 ms |
| `finalize/finish` | 2.793 ms | 2.679 ms | +4.2% | 5 runs | 2.679 ms → 2.714 ms → 3.541 ms → 2.621 ms → 2.393 ms |
| `finalize/finish_with_mounts` | 2.523 ms | 2.761 ms | -8.6% | 5 runs | 2.551 ms → 2.761 ms → 2.983 ms → 2.924 ms → 2.446 ms |
| `finalize/report_depth2_json` | 93.04 µs | 108.5 µs | -14.2% | 5 runs | 124.2 µs → 108.5 µs → 123.3 µs → 104.3 µs → 83.32 µs |
| `overlapping_roots/nested` | 10.06 ms | 6.082 ms | +65.5% | 5 runs | 5.865 ms → 6.082 ms → 6.523 ms → 6.247 ms → 2.537 ms |
| `overlapping_roots/single` | 7.723 ms | 4.522 ms | +70.8% | 5 runs | 5.504 ms → 4.522 ms → 7.544 ms → 4.146 ms → 2.382 ms |
| `plan/aliases/build` | 209 µs | 203.4 µs | +2.8% | 5 runs | 159.1 µs → 203.4 µs → 186.8 µs → 216.4 µs → 224.9 µs |
| `plan/competing/build` | 5.929 ms | 5.465 ms | +8.5% | 5 runs | 5.148 ms → 5.584 ms → 5.465 ms → 9.605 ms → 4.908 ms |
| `plan/hard_links/build` | 7.506 ms | 7.744 ms | -3.1% | 5 runs | 6.473 ms → 7.978 ms → 6.674 ms → 7.744 ms → 7.982 ms |
| `plan/hard_links/interrupt` | 3.984 ms | 4.265 ms | -6.6% | 5 runs | 3.21 ms → 4.265 ms → 4.475 ms → 4.294 ms → 3.889 ms |
| `plan/hard_links/json` | 107.4 µs | 104.3 µs | +3.0% | 5 runs | 104.3 µs → 110.6 µs → 102.5 µs → 148.2 µs → 102.9 µs |
| `plan/hard_links/report` | 2.095 ms | 1.982 ms | +5.7% | 5 runs | 1.735 ms → 2.158 ms → 1.982 ms → 2.619 ms → 1.75 ms |
| `plan/hard_links/select_all_clear` | 318.7 ns | 348.6 ns | -8.6% | 5 runs | 311.7 ns → 396 ns → 348.6 ns → 343.8 ns → 411.6 ns |
| `plan/hard_links/selection_totals` | 1.768 ms | 1.83 ms | -3.4% | 5 runs | 1.813 ms → 2.063 ms → 1.83 ms → 1.617 ms → 2.081 ms |
| `plan/hard_links/text` | 44.99 µs | 45.11 µs | -0.3% | 5 runs | 36.36 µs → 45.11 µs → 50.98 µs → 54.45 µs → 37.89 µs |
| `plan/home_diagnostics/build` | 3.39 ms | 3.222 ms | +5.2% | 5 runs | 3.222 ms → 2.515 ms → 2.517 ms → 4.581 ms → 3.479 ms |
| `plan/home_diagnostics/full_json` | 8.605 ms | 7.881 ms | +9.2% | 5 runs | 7.881 ms → 10.78 ms → 7.457 ms → 9.909 ms → 7.514 ms |
| `plan/home_diagnostics/full_report` | 4.428 ms | 4.539 ms | -2.5% | 5 runs | 3.461 ms → 4.993 ms → 4.938 ms → 4.433 ms → 4.539 ms |
| `plan/home_diagnostics/limited_json` | 72.75 µs | 97.47 µs | -25.4% | 5 runs | 64.81 µs → 97.82 µs → 136.4 µs → 97.47 µs → 70.76 µs |
| `plan/home_diagnostics/limited_report` | 35.91 µs | 47.69 µs | -24.7% | 5 runs | 38.56 µs → 42.47 µs → 59.21 µs → 59.18 µs → 47.69 µs |
| `plan/home_diagnostics/limited_text` | 37.47 µs | 27.57 µs | +35.9% | 5 runs | 24.22 µs → 29.24 µs → 26.17 µs → 40.56 µs → 27.57 µs |
| `plan/nested_units/build` | 54.56 µs | 69.6 µs | -21.6% | 5 runs | 52.71 µs → 63.25 µs → 69.6 µs → 72.28 µs → 70.81 µs |
| `plan/no_candidates/build` | 8.961 µs | 6.791 µs | +31.9% | 5 runs | 6.791 µs → 6.424 µs → 6.39 µs → 9.247 µs → 7.183 µs |
| `plan/workspace/build` | 912.2 µs | 1.01 ms | -9.7% | 5 runs | 890.1 µs → 905.7 µs → 1.103 ms → 1.01 ms → 1.02 ms |
| `plan/workspace/interrupt` | 643.6 µs | 766.5 µs | -16.0% | 5 runs | 586.3 µs → 694.9 µs → 820 µs → 766.5 µs → 876.3 µs |
| `plan/workspace/json` | 1.037 ms | 1.079 ms | -3.9% | 5 runs | 912.1 µs → 1.079 ms → 1 ms → 1.134 ms → 1.164 ms |
| `plan/workspace/report` | 225.2 µs | 252.9 µs | -11.0% | 5 runs | 210.4 µs → 266.5 µs → 241.8 µs → 252.9 µs → 300.1 µs |
| `plan/workspace/select_all_clear` | 2.786 µs | 2.63 µs | +5.9% | 5 runs | 2.338 µs → 2.718 µs → 2.604 µs → 2.899 µs → 2.63 µs |
| `plan/workspace/selection_totals` | 2.491 µs | 2.569 µs | -3.1% | 5 runs | 2.285 µs → 3.105 µs → 2.569 µs → 2.484 µs → 2.915 µs |
| `plan/workspace/text` | 402.4 µs | 392.1 µs | +2.6% | 5 runs | 347.2 µs → 429.2 µs → 392 µs → 392.1 µs → 413.4 µs |
| `policy/100k/assess_artifacts` | 264.8 µs | 317.3 µs | -16.5% | 5 runs | 325.6 µs → 294.9 µs → 317.3 µs → 385.1 µs → 264.8 µs |
| `policy/100k/assess_point_x1000` | 1.28 ms | 1.168 ms | +9.6% | 5 runs | 1.168 ms → 796.5 µs → 1.041 ms → 1.47 ms → 1.242 ms |
| `policy/100k/assessor_new` | 72.69 µs | 79.12 µs | -8.1% | 5 runs | 74.7 µs → 79.12 µs → 90.85 µs → 105.8 µs → 71.34 µs |
| `policy/400k/assess_artifacts` | 833.5 µs | 793.1 µs | +5.1% | 5 runs | 963.5 µs → 775.7 µs → 793.1 µs → 1.186 ms → 745.1 µs |
| `policy/400k/assess_point_x1000` | 2.762 ms | 2.772 ms | -0.4% | 5 runs | 3.054 ms → 2.772 ms → 2.219 ms → 4.197 ms → 2.409 ms |
| `policy/400k/assessor_new` | 266.5 µs | 222.3 µs | +19.9% | 5 runs | 276.1 µs → 222.3 µs → 221.7 µs → 337.9 µs → 208.4 µs |
| `policy/800k/assess_artifacts` | 3.29 ms | 2.778 ms | +18.4% | 5 runs | 2.849 ms → 2.269 ms → 2.778 ms → 3.249 ms → 2.191 ms |
| `policy/800k/assess_point_x1000` | 4.986 ms | 4.175 ms | +19.4% | 5 runs | 4.584 ms → 3.986 ms → 2.974 ms → 4.833 ms → 4.175 ms |
| `policy/800k/assessor_new` | 825.5 µs | 792.8 µs | +4.1% | 5 runs | 898.4 µs → 655.3 µs → 792.8 µs → 1.098 ms → 692 µs |
| `policy/alias_roots/assess_points_x1` | 3.978 µs | 5.039 µs | -21.1% | 5 runs | 4.255 µs → 4.334 µs → 5.039 µs → 5.8 µs → 5.379 µs |
| `policy/alias_roots/assessor_new` | 91.82 µs | 104.6 µs | -12.2% | 5 runs | 99.51 µs → 104.6 µs → 92.91 µs → 129.6 µs → 109.6 µs |
| `policy/boundaries/assess_points_x100` | 7.731 ms | 9.717 ms | -20.4% | 5 runs | 9.717 ms → 10.72 ms → 7.773 ms → 9.672 ms → 14.48 ms |
| `policy/boundaries/assessor_new` | 1.152 ms | 1.18 ms | -2.4% | 5 runs | 1.18 ms → 1.155 ms → 1.152 ms → 1.803 ms → 2.17 ms |
| `policy/collection_members/assess_points_x100` | 56.33 µs | 63.57 µs | -11.4% | 5 runs | 62.61 µs → 63.57 µs → 56.81 µs → 68.74 µs → 100.3 µs |
| `policy/collection_members/assessor_new` | 843.6 ns | 872.3 ns | -3.3% | 5 runs | 858.7 ns → 872.3 ns → 826.3 ns → 933.9 ns → 1.502 µs |
| `policy/deep_nesting/assess_points_x1` | 4.338 µs | 4.163 µs | +4.2% | 5 runs | 5.936 µs → 4.163 µs → 4.039 µs → 6.561 µs → 4.004 µs |
| `policy/deep_nesting/assessor_new` | 34.63 µs | 28.53 µs | +21.4% | 5 runs | 33.63 µs → 28.42 µs → 28.36 µs → 36.91 µs → 28.53 µs |
| `policy/interactive/browse_1000_x10` | 1.713 ms | 1.895 ms | -9.6% | 5 runs | 1.738 ms → 1.895 ms → 1.697 ms → 2.38 ms → 2.063 ms |
| `policy/many_labels/assess_points_x1` | 1.591 ms | 1.506 ms | +5.7% | 5 runs | 1.506 ms → 1.232 ms → 1.394 ms → 2.997 ms → 2.565 ms |
| `policy/many_labels/assessor_new` | 7.855 ms | 6.429 ms | +22.2% | 5 runs | 6.274 ms → 6.429 ms → 6.134 ms → 8.37 ms → 8.136 ms |
| `policy/multi_attach/assess_points_x1` | 21.77 µs | 18.28 µs | +19.1% | 5 runs | 17.59 µs → 18.28 µs → 15.45 µs → 21.36 µs → 19.27 µs |
| `policy/multi_attach/assessor_new` | 221.4 µs | 266.7 µs | -17.0% | 5 runs | 258.2 µs → 266.7 µs → 233 µs → 339.8 µs → 362.6 µs |
| `policy/nested_roots/assess_points_x1` | 4.136 µs | 5.312 µs | -22.1% | 5 runs | 5.312 µs → 4.249 µs → 3.999 µs → 5.99 µs → 5.672 µs |
| `policy/nested_roots/assessor_new` | 56.11 µs | 52.56 µs | +6.8% | 5 runs | 57.07 µs → 51.63 µs → 52.56 µs → 72.95 µs → 50.52 µs |
| `policy/nested_worktrees/assess_top` | 617.6 ns | 532.5 ns | +16.0% | 5 runs | 617.3 ns → 532.5 ns → 524.9 ns → 697.2 ns → 526 ns |
| `policy/nested_worktrees/assessor_new` | 22.1 ms | 19.55 ms | +13.1% | 5 runs | 22.94 ms → 17.86 ms → 18.37 ms → 25.74 ms → 19.55 ms |
| `policy/registry_build` | 6.177 µs | 7.227 µs | -14.5% | 5 runs | 6.31 µs → 8.148 µs → 6.451 µs → 9.321 µs → 7.227 µs |
| `render_depth2/json` | 88.99 µs | 100.1 µs | -11.1% | 5 runs | 100.1 µs → 92.67 µs → 94.99 µs → 121.3 µs → 116.1 µs |
| `render_depth2/text` | 108.4 µs | 133.2 µs | -18.6% | 5 runs | 109.5 µs → 177.4 µs → 119.2 µs → 133.2 µs → 142.4 µs |
| `tui/100k/cursor_move_and_frame_200x60` | 353 µs | 670.5 µs | -47.4% | 2 runs | — → — → — → 530.2 µs → 810.9 µs |
| `tui/100k/details_scroll_and_frame_200x60` | 469.4 µs | 687.2 µs | -31.7% | 2 runs | — → — → — → 874.6 µs → 499.8 µs |
| `tui/100k/enter_and_leave` | 833.9 ns | 1.315 µs | -36.6% | 2 runs | — → — → — → 1.201 µs → 1.429 µs |
| `tui/100k/global_search_name` | 1.302 ms | 2.14 ms | -39.1% | 2 runs | — → — → — → 2.233 ms → 2.047 ms |
| `tui/100k/global_search_path` | 2.939 ms | 4.51 ms | -34.8% | 2 runs | — → — → — → 4.433 ms → 4.586 ms |
| `tui/100k/largest_files_45mb` | 1.271 ms | 2 ms | -36.5% | 2 runs | — → — → — → 2.212 ms → 1.789 ms |
| `tui/100k/rescan/capture_and_reconcile_100k` | 31.94 ms | 34.86 ms | -8.4% | 2 runs | — → — → — → 42.13 ms → 27.6 ms |
| `tui/100k/rescan/capture_and_reconcile_10k` | 3.26 ms | 5.929 ms | -45.0% | 2 runs | — → — → — → 7.127 ms → 4.732 ms |
| `tui/100k/rescan/path_only_carry_100k` | 29.33 ms | 34.97 ms | -16.1% | 2 runs | — → — → — → 40.12 ms → 29.81 ms |
| `tui/100k/rescan/path_only_carry_10k` | 3.63 ms | 5.686 ms | -36.2% | 2 runs | — → — → — → 6.832 ms → 4.54 ms |
| `tui/100k/select_toggle_sync_totals` | 507.2 ns | 836.5 ns | -39.4% | 2 runs | — → — → — → 851.2 ns → 821.9 ns |
| `tui/100k/selection_local_unique_everything` | 4.202 ms | 5.446 ms | -22.8% | 2 runs | — → — → — → 6.167 ms → 4.725 ms |
| `tui/1m/cursor_move_and_frame_200x60` | 671.6 µs | 764.1 µs | -12.1% | 2 runs | — → — → — → 796.5 µs → 731.7 µs |
| `tui/1m/details_scroll_and_frame_200x60` | 648.1 µs | 753.3 µs | -14.0% | 2 runs | — → — → — → 828.6 µs → 678.1 µs |
| `tui/1m/enter_and_leave` | 3.61 µs | 4.211 µs | -14.3% | 2 runs | — → — → — → 4.12 µs → 4.301 µs |
| `tui/1m/global_search_name` | 10.03 ms | 10.46 ms | -4.1% | 2 runs | — → — → — → 10.75 ms → 10.17 ms |
| `tui/1m/global_search_path` | 27.24 ms | 31.33 ms | -13.1% | 2 runs | — → — → — → 33.4 ms → 29.26 ms |
| `tui/1m/largest_files_45mb` | 13.96 ms | 16.27 ms | -14.2% | 2 runs | — → — → — → 17.61 ms → 14.93 ms |
| `tui/1m/rescan/capture_and_reconcile_100k` | 49.9 ms | 55.16 ms | -9.5% | 2 runs | — → — → — → 55.78 ms → 54.53 ms |
| `tui/1m/rescan/capture_and_reconcile_10k` | 7.827 ms | 9.837 ms | -20.4% | 2 runs | — → — → — → 10.81 ms → 8.866 ms |
| `tui/1m/rescan/path_only_carry_100k` | 49.92 ms | 60.18 ms | -17.0% | 2 runs | — → — → — → 66.5 ms → 53.86 ms |
| `tui/1m/rescan/path_only_carry_10k` | 9.711 ms | 11.44 ms | -15.1% | 2 runs | — → — → — → 13.8 ms → 9.088 ms |
| `tui/1m/select_toggle_sync_totals` | 489.2 ns | 568.2 ns | -13.9% | 2 runs | — → — → — → 628.5 ns → 507.9 ns |
| `tui/1m/selection_local_unique_everything` | 56.3 ms | 64.94 ms | -13.3% | 2 runs | — → — → — → 67.91 ms → 61.97 ms |
| `tui/500k/cursor_move_and_frame_200x60` | 666 µs | 807.9 µs | -17.6% | 2 runs | — → — → — → 931 µs → 684.8 µs |
| `tui/500k/details_scroll_and_frame_200x60` | 645.2 µs | 758.1 µs | -14.9% | 2 runs | — → — → — → 868.6 µs → 647.5 µs |
| `tui/500k/enter_and_leave` | 2.255 µs | 2.524 µs | -10.7% | 2 runs | — → — → — → 2.81 µs → 2.239 µs |
| `tui/500k/global_search_name` | 5.378 ms | 6.013 ms | -10.6% | 2 runs | — → — → — → 6.633 ms → 5.393 ms |
| `tui/500k/global_search_path` | 14.37 ms | 16.59 ms | -13.4% | 2 runs | — → — → — → 19.2 ms → 13.99 ms |
| `tui/500k/largest_files_45mb` | 7.26 ms | 8.269 ms | -12.2% | 2 runs | — → — → — → 9.665 ms → 6.873 ms |
| `tui/500k/rescan/capture_and_reconcile_100k` | 34.77 ms | 40.02 ms | -13.1% | 2 runs | — → — → — → 44.84 ms → 35.19 ms |
| `tui/500k/rescan/capture_and_reconcile_10k` | 6.875 ms | 7.329 ms | -6.2% | 2 runs | — → — → — → 7.796 ms → 6.862 ms |
| `tui/500k/rescan/path_only_carry_100k` | 36.23 ms | 39.48 ms | -8.2% | 2 runs | — → — → — → 42.28 ms → 36.68 ms |
| `tui/500k/rescan/path_only_carry_10k` | 7.338 ms | 7.677 ms | -4.4% | 2 runs | — → — → — → 8.03 ms → 7.325 ms |
| `tui/500k/select_toggle_sync_totals` | 514 ns | 563.5 ns | -8.8% | 2 runs | — → — → — → 636.3 ns → 490.6 ns |
| `tui/500k/selection_local_unique_everything` | 25.77 ms | 31.26 ms | -17.6% | 2 runs | — → — → — → 34.38 ms → 28.15 ms |
| `tui/review/add_matching_input` | 22.82 µs | 23.1 µs | -1.2% | 2 runs | — → — → — → 24.25 µs → 21.95 µs |
| `tui/review/cached_return` | 146.8 ns | 138.5 ns | +6.0% | 2 runs | — → — → — → 151.3 ns → 125.7 ns |
| `tui/review/cursor_and_frame` | 512 µs | 597.6 µs | -14.3% | 2 runs | — → — → — → 667.8 µs → 527.5 µs |
| `tui/review/diagnostic_page_keys` | 133.6 ns | 134.9 ns | -1.0% | 2 runs | — → — → — → 147.2 ns → 122.6 ns |
| `tui/review/filter_diagnostics` | 91.26 µs | 92.39 µs | -1.2% | 2 runs | — → — → — → 106.1 µs → 78.7 µs |
| `tui/review/hard_link_accounting` | 4.938 ms | 4.375 ms | +12.9% | 2 runs | — → — → — → 4.607 ms → 4.143 ms |
| `tui/review/list_failure_and_recovery` | 14.51 µs | 15.1 µs | -3.9% | 2 runs | — → — → — → 15.94 µs → 14.27 µs |
| `tui/review/open_existing_scan_end_to_end` | 13.35 ms | 14.48 ms | -7.8% | 2 runs | — → — → — → 15.7 ms → 13.27 ms |
| `tui/review/planner_only` | 15.16 ms | 15.91 ms | -4.7% | 2 runs | — → — → — → 16.98 ms → 14.83 ms |
| `tui/review/prepare_and_publish` | 18.64 ms | 15.02 ms | +24.1% | 2 runs | — → — → — → 16.48 ms → 13.57 ms |
| `tui/review/rescan_invalidation` | 3.764 µs | 3.956 µs | -4.9% | 2 runs | — → — → — → 4.231 µs → 3.682 µs |
| `tui/review/resize_open_details` | 26.75 µs | 27.91 µs | -4.2% | 2 runs | — → — → — → 30.4 µs → 25.41 µs |
| `tui/review/same_list_refresh` | 17.02 µs | 14.4 µs | +18.2% | 2 runs | — → — → — → 15.31 µs → 13.49 µs |
| `tui/review/toggle_input` | 213 ns | 213.3 ns | -0.1% | 2 runs | — → — → — → 239.3 ns → 187.3 ns |
| `tui/wide100k/cursor_move_and_frame_200x60` | 778.7 µs | 805.4 µs | -3.3% | 2 runs | — → — → — → 867.7 µs → 743.2 µs |
| `tui/wide100k/listing_entries_allocated` | 1.343 ms | 1.426 ms | -5.9% | 2 runs | — → — → — → 1.483 ms → 1.37 ms |
| `tui/wide100k/listing_entries_unique` | 1.431 ms | 1.442 ms | -0.7% | 2 runs | — → — → — → 1.545 ms → 1.338 ms |
| `tui/wide100k/listing_kind_allocated` | 8.244 ms | 8.109 ms | +1.7% | 2 runs | — → — → — → 8.653 ms → 7.565 ms |
| `tui/wide100k/listing_kind_unique` | 8.091 ms | 8.627 ms | -6.2% | 2 runs | — → — → — → 8.723 ms → 8.531 ms |
| `tui/wide100k/listing_modified_allocated` | 3.157 ms | 3.683 ms | -14.3% | 2 runs | — → — → — → 3.706 ms → 3.66 ms |
| `tui/wide100k/listing_modified_unique` | 3.199 ms | 3.482 ms | -8.2% | 2 runs | — → — → — → 3.665 ms → 3.3 ms |
| `tui/wide100k/listing_name_allocated` | 1.206 ms | 1.446 ms | -16.6% | 2 runs | — → — → — → 1.485 ms → 1.408 ms |
| `tui/wide100k/listing_name_unique` | 1.22 ms | 1.423 ms | -14.3% | 2 runs | — → — → — → 1.51 ms → 1.335 ms |
| `tui/wide100k/listing_size_allocated` | 3.648 ms | 3.634 ms | +0.4% | 2 runs | — → — → — → 3.943 ms → 3.324 ms |
| `tui/wide100k/listing_size_unique` | 3.009 ms | 3.433 ms | -12.4% | 2 runs | — → — → — → 3.633 ms → 3.233 ms |
| `tui/wide100k/local_filter_keystroke` | 6.9 ms | 7.177 ms | -3.9% | 2 runs | — → — → — → 7.404 ms → 6.95 ms |
| `tui/wide100k/open_dir` | 3.814 ms | 3.819 ms | -0.1% | 2 runs | — → — → — → 4.115 ms → 3.523 ms |
