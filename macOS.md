## Sweep performance · macOS 15 arm64

`55759db3658d` · 2027-01-01T15:28:56+00:00 · Apple M1 (Virtual) (3 CPUs) · rustc 1.100.1 (20ddd0171 2026-11-25)

175 measured, 175 compared, **7 possible slowdowns**. Build and discovery took 212.78 s, measurements took 273.86 s.

Recent matching main runs (oldest first) — `0a3e307b5f49` (2026-12-24), `939d0f93e192` (2026-12-25), `3aa2279323ea` (2026-12-27), `5b6734ba0d96` (2026-12-27), `55759db3658d` (2026-12-31)

### Review these changes

- policy/boundaries/assess_points_x100 +49.7% (9.672 ms → 14.48 ms)
- policy/boundaries/assessor_new +86.3% (1.165 ms → 2.17 ms)
- policy/collection_members/assess_points_x100 +60.3% (62.61 µs → 100.3 µs)
- policy/collection_members/assessor_new +72.2% (872.3 ns → 1.502 µs)
- policy/many_labels/assessor_new +29.7% (6.274 ms → 8.136 ms)
- policy/nested_roots/assess_points_x1 +33.5% (4.249 µs → 5.672 µs)
- tui/100k/cursor_move_and_frame_200x60 +53.0% (530.2 µs → 810.9 µs)

Lower is faster. Review increases of at least 15% that clear the uncertainty and historical variability checks. Timing is advisory.

| Benchmark | Median | Reference | Change | Evidence | Prior medians, oldest first |
|---|---:|---:|---:|---|---|
| `classify/100k/analysis` | 10.15 ms | 13.36 ms | -24.1% | 1 run | — → — → — → — → 13.36 ms |
| `classify/100k/cancel_before_start` | 24.16 µs | 31.98 µs | -24.4% | 1 run | — → — → — → — → 31.98 µs |
| `classify/100k/classify` | 3.235 ms | 4.739 ms | -31.7% | 1 run | — → — → — → — → 4.739 ms |
| `classify/100k/contributors_inferred` | 9.504 µs | 12.87 µs | -26.2% | 1 run | — → — → — → — → 12.87 µs |
| `classify/100k/effective_lookup_x1000` | 102.7 µs | 130.3 µs | -21.2% | 1 run | — → — → — → — → 130.3 µs |
| `classify/100k/grouped_report` | 2.98 µs | 3.615 µs | -17.6% | 1 run | — → — → — → — → 3.615 µs |
| `classify/100k/grouped_report_filtered` | 4.021 µs | 5.491 µs | -26.8% | 1 run | — → — → — → — → 5.491 µs |
| `classify/100k/summary` | 3.01 ms | 4.58 ms | -34.3% | 1 run | — → — → — → — → 4.58 ms |
| `classify/400k/analysis` | 56.48 ms | 70.31 ms | -19.7% | 1 run | — → — → — → — → 70.31 ms |
| `classify/400k/cancel_before_start` | 33.8 µs | 30.49 µs | +10.9% | 1 run | — → — → — → — → 30.49 µs |
| `classify/400k/classify` | 14.04 ms | 22.63 ms | -38.0% | 1 run | — → — → — → — → 22.63 ms |
| `classify/400k/contributors_inferred` | 54.42 µs | 66.13 µs | -17.7% | 1 run | — → — → — → — → 66.13 µs |
| `classify/400k/effective_lookup_x1000` | 197.7 µs | 169.2 µs | +16.8% | 1 run | — → — → — → — → 169.2 µs |
| `classify/400k/grouped_report` | 8.975 µs | 11.85 µs | -24.2% | 1 run | — → — → — → — → 11.85 µs |
| `classify/400k/grouped_report_filtered` | 13.37 µs | 14.82 µs | -9.8% | 1 run | — → — → — → — → 14.82 µs |
| `classify/400k/summary` | 19.4 ms | 27.76 ms | -30.1% | 1 run | — → — → — → — → 27.76 ms |
| `classify/800k/analysis` | 139.3 ms | 137.1 ms | +1.6% | 1 run | — → — → — → — → 137.1 ms |
| `classify/800k/cancel_before_start` | 26.64 µs | 26.07 µs | +2.2% | 1 run | — → — → — → — → 26.07 µs |
| `classify/800k/classify` | 40.32 ms | 38.76 ms | +4.0% | 1 run | — → — → — → — → 38.76 ms |
| `classify/800k/contributors_inferred` | 175.6 µs | 203.7 µs | -13.8% | 1 run | — → — → — → — → 203.7 µs |
| `classify/800k/effective_lookup_x1000` | 191.1 µs | 187.4 µs | +2.0% | 1 run | — → — → — → — → 187.4 µs |
| `classify/800k/grouped_report` | 32.79 µs | 30.39 µs | +7.9% | 1 run | — → — → — → — → 30.39 µs |
| `classify/800k/grouped_report_filtered` | 44.42 µs | 44.76 µs | -0.8% | 1 run | — → — → — → — → 44.76 µs |
| `classify/800k/summary` | 56.72 ms | 57.28 ms | -1.0% | 1 run | — → — → — → — → 57.28 ms |
| `classify/explorer/artifacts_regroup` | 28.91 µs | 28.15 µs | +2.7% | 1 run | — → — → — → — → 28.15 µs |
| `classify/explorer/artifacts_unclassified_toggle` | 14.98 µs | 13.71 µs | +9.3% | 1 run | — → — → — → — → 13.71 µs |
| `classify/explorer/artifacts_view_frame_200x60` | 209.2 µs | 249.8 µs | -16.2% | 1 run | — → — → — → — → 249.8 µs |
| `classify/explorer/explorer_frame_with_labels_200x60` | 351.8 µs | 297.4 µs | +18.3% | 1 run | — → — → — → — → 297.4 µs |
| `classify/explorer/listing_ecosystem_filter` | 893.6 µs | 909.5 µs | -1.7% | 1 run | — → — → — → — → 909.5 µs |
| `classify/explorer/listing_no_label_filter` | 156.5 µs | 126 µs | +24.2% | 1 run | — → — → — → — → 126 µs |
| `classify/explorer/listing_unclassified_filter` | 971.1 µs | 991.8 µs | -2.1% | 1 run | — → — → — → — → 991.8 µs |
| `classify/locations/broad_home` | 547.9 µs | 632.3 µs | -13.3% | 1 run | — → — → — → — → 632.3 µs |
| `classify/locations/narrow_dir_root` | 28.44 µs | 39.21 µs | -27.5% | 1 run | — → — → — → — → 39.21 µs |
| `classify/locations/narrow_file_root` | 35.94 µs | 37.17 µs | -3.3% | 1 run | — → — → — → — → 37.17 µs |
| `classify/locations/overlapping_roots` | 1.722 ms | 2.338 ms | -26.4% | 1 run | — → — → — → — → 2.338 ms |
| `classify/locations/wildcard_var_folders` | 2.367 ms | 2.953 ms | -19.9% | 1 run | — → — → — → — → 2.953 ms |
| `classify/nested/analysis` | 50.03 ms | 52.19 ms | -4.2% | 1 run | — → — → — → — → 52.19 ms |
| `classify/nested/classify` | 7.063 ms | 7.076 ms | -0.2% | 1 run | — → — → — → — → 7.076 ms |
| `classify/nested/contributors_inferred` | 709.2 µs | 681.7 µs | +4.0% | 1 run | — → — → — → — → 681.7 µs |
| `classify/nested/grouped_report_filtered_by_confidence` | 275.3 µs | 296.5 µs | -7.2% | 1 run | — → — → — → — → 296.5 µs |
| `classify/nested/grouped_report_filtered_by_ecosystem` | 268.8 µs | 267.7 µs | +0.4% | 1 run | — → — → — → — → 267.7 µs |
| `classify/nested/grouped_report_filtered_by_kind` | 272.9 µs | 290.6 µs | -6.1% | 1 run | — → — → — → — → 290.6 µs |
| `classify/nested/grouped_report_filtered_by_location` | 297.1 µs | 298.4 µs | -0.4% | 1 run | — → — → — → — → 298.4 µs |
| `classify/nested/summary` | 22.58 ms | 29.59 ms | -23.7% | 1 run | — → — → — → — → 29.59 ms |
| `classify/wide/child_tags` | 66.84 µs | 60.04 µs | +11.3% | 1 run | — → — → — → — → 60.04 µs |
| `classify/wide/classify` | 269.5 µs | 208.7 µs | +29.1% | 1 run | — → — → — → — → 208.7 µs |
| `darwin_scan/Bulk/1` | 21.59 ms | 27.96 ms | -22.8% | 5 runs | 27.21 ms → 27.96 ms → 33.24 ms → 30.56 ms → 21.29 ms |
| `darwin_scan/Bulk/8` | 6.127 ms | 20.27 ms | -69.8% | 5 runs | 21.95 ms → 19.56 ms → 20.27 ms → 31.39 ms → 6.28 ms |
| `darwin_scan/Fstatat/1` | 27.29 ms | 33.26 ms | -17.9% | 5 runs | 27.15 ms → 42.08 ms → 37.28 ms → 33.26 ms → 26.11 ms |
| `darwin_scan/Fstatat/8` | 14.43 ms | 23.08 ms | -37.5% | 5 runs | 25.58 ms → 23.08 ms → 16.58 ms → 34.83 ms → 13.09 ms |
| `engine/workers/1` | 8.341 ms | 15.29 ms | -45.4% | 5 runs | 9.785 ms → 15.29 ms → 35.4 ms → 16.43 ms → 5.239 ms |
| `engine/workers/16` | 7.826 ms | 14.96 ms | -47.7% | 5 runs | 30.14 ms → 12.58 ms → 14.96 ms → 15.05 ms → 8.598 ms |
| `engine/workers/4` | 8.149 ms | 14.17 ms | -42.5% | 5 runs | 45.08 ms → 13.98 ms → 14.17 ms → 26.46 ms → 8.554 ms |
| `finalize/files_top50` | 5.268 ms | 5.108 ms | +3.1% | 5 runs | 5.395 ms → 4.74 ms → 4.558 ms → 6.511 ms → 5.108 ms |
| `finalize/finish` | 2.393 ms | 2.714 ms | -11.8% | 5 runs | 3.047 ms → 2.679 ms → 2.714 ms → 3.541 ms → 2.621 ms |
| `finalize/finish_with_mounts` | 2.446 ms | 2.924 ms | -16.4% | 5 runs | 3.355 ms → 2.551 ms → 2.761 ms → 2.983 ms → 2.924 ms |
| `finalize/report_depth2_json` | 83.32 µs | 123.3 µs | -32.4% | 5 runs | 126.2 µs → 124.2 µs → 108.5 µs → 123.3 µs → 104.3 µs |
| `overlapping_roots/nested` | 2.537 ms | 6.082 ms | -58.3% | 5 runs | 5.548 ms → 5.865 ms → 6.082 ms → 6.523 ms → 6.247 ms |
| `overlapping_roots/single` | 2.382 ms | 5.504 ms | -56.7% | 5 runs | 6.019 ms → 5.504 ms → 4.522 ms → 7.544 ms → 4.146 ms |
| `plan/aliases/build` | 224.9 µs | 203.4 µs | +10.6% | 5 runs | 238.1 µs → 159.1 µs → 203.4 µs → 186.8 µs → 216.4 µs |
| `plan/competing/build` | 4.908 ms | 5.584 ms | -12.1% | 5 runs | 6.796 ms → 5.148 ms → 5.584 ms → 5.465 ms → 9.605 ms |
| `plan/hard_links/build` | 7.982 ms | 7.744 ms | +3.1% | 5 runs | 8.414 ms → 6.473 ms → 7.978 ms → 6.674 ms → 7.744 ms |
| `plan/hard_links/interrupt` | 3.889 ms | 4.265 ms | -8.8% | 5 runs | 4.243 ms → 3.21 ms → 4.265 ms → 4.475 ms → 4.294 ms |
| `plan/hard_links/json` | 102.9 µs | 110.6 µs | -6.9% | 5 runs | 133.2 µs → 104.3 µs → 110.6 µs → 102.5 µs → 148.2 µs |
| `plan/hard_links/report` | 1.75 ms | 2.106 ms | -16.9% | 5 runs | 2.106 ms → 1.735 ms → 2.158 ms → 1.982 ms → 2.619 ms |
| `plan/hard_links/select_all_clear` | 411.6 ns | 348.6 ns | +18.1% | 5 runs | 413.7 ns → 311.7 ns → 396 ns → 348.6 ns → 343.8 ns |
| `plan/hard_links/selection_totals` | 2.081 ms | 1.83 ms | +13.7% | 5 runs | 2.224 ms → 1.813 ms → 2.063 ms → 1.83 ms → 1.617 ms |
| `plan/hard_links/text` | 37.89 µs | 45.11 µs | -16.0% | 5 runs | 43.96 µs → 36.36 µs → 45.11 µs → 50.98 µs → 54.45 µs |
| `plan/home_diagnostics/build` | 3.479 ms | 3.119 ms | +11.6% | 5 runs | 3.119 ms → 3.222 ms → 2.515 ms → 2.517 ms → 4.581 ms |
| `plan/home_diagnostics/full_json` | 7.514 ms | 7.881 ms | -4.7% | 5 runs | 7.609 ms → 7.881 ms → 10.78 ms → 7.457 ms → 9.909 ms |
| `plan/home_diagnostics/full_report` | 4.539 ms | 4.433 ms | +2.4% | 5 runs | 3.477 ms → 3.461 ms → 4.993 ms → 4.938 ms → 4.433 ms |
| `plan/home_diagnostics/limited_json` | 70.76 µs | 97.47 µs | -27.4% | 5 runs | 78.49 µs → 64.81 µs → 97.82 µs → 136.4 µs → 97.47 µs |
| `plan/home_diagnostics/limited_report` | 47.69 µs | 42.47 µs | +12.3% | 5 runs | 40.07 µs → 38.56 µs → 42.47 µs → 59.21 µs → 59.18 µs |
| `plan/home_diagnostics/limited_text` | 27.57 µs | 26.17 µs | +5.3% | 5 runs | 22.45 µs → 24.22 µs → 29.24 µs → 26.17 µs → 40.56 µs |
| `plan/nested_units/build` | 70.81 µs | 69.6 µs | +1.7% | 5 runs | 82.61 µs → 52.71 µs → 63.25 µs → 69.6 µs → 72.28 µs |
| `plan/no_candidates/build` | 7.183 µs | 6.791 µs | +5.8% | 5 runs | 8.364 µs → 6.791 µs → 6.424 µs → 6.39 µs → 9.247 µs |
| `plan/workspace/build` | 1.02 ms | 1.01 ms | +1.0% | 5 runs | 1.111 ms → 890.1 µs → 905.7 µs → 1.103 ms → 1.01 ms |
| `plan/workspace/interrupt` | 876.3 µs | 711.8 µs | +23.1% | 5 runs | 711.8 µs → 586.3 µs → 694.9 µs → 820 µs → 766.5 µs |
| `plan/workspace/json` | 1.164 ms | 1.079 ms | +7.9% | 5 runs | 1.195 ms → 912.1 µs → 1.079 ms → 1 ms → 1.134 ms |
| `plan/workspace/report` | 300.1 µs | 252.9 µs | +18.7% | 5 runs | 280.9 µs → 210.4 µs → 266.5 µs → 241.8 µs → 252.9 µs |
| `plan/workspace/select_all_clear` | 2.63 µs | 2.718 µs | -3.2% | 5 runs | 3.244 µs → 2.338 µs → 2.718 µs → 2.604 µs → 2.899 µs |
| `plan/workspace/selection_totals` | 2.915 µs | 2.569 µs | +13.5% | 5 runs | 3.342 µs → 2.285 µs → 3.105 µs → 2.569 µs → 2.484 µs |
| `plan/workspace/text` | 413.4 µs | 392.1 µs | +5.4% | 5 runs | 453.8 µs → 347.2 µs → 429.2 µs → 392 µs → 392.1 µs |
| `policy/100k/assess_artifacts` | 264.8 µs | 317.3 µs | -16.5% | 5 runs | 218.7 µs → 325.6 µs → 294.9 µs → 317.3 µs → 385.1 µs |
| `policy/100k/assess_point_x1000` | 1.242 ms | 1.041 ms | +19.4% | 5 runs | 691.9 µs → 1.168 ms → 796.5 µs → 1.041 ms → 1.47 ms |
| `policy/100k/assessor_new` | 71.34 µs | 79.12 µs | -9.8% | 5 runs | 64.68 µs → 74.7 µs → 79.12 µs → 90.85 µs → 105.8 µs |
| `policy/400k/assess_artifacts` | 745.1 µs | 793.1 µs | -6.0% | 5 runs | 600 µs → 963.5 µs → 775.7 µs → 793.1 µs → 1.186 ms |
| `policy/400k/assess_point_x1000` | 2.409 ms | 2.772 ms | -13.1% | 5 runs | 1.732 ms → 3.054 ms → 2.772 ms → 2.219 ms → 4.197 ms |
| `policy/400k/assessor_new` | 208.4 µs | 222.3 µs | -6.3% | 5 runs | 175.4 µs → 276.1 µs → 222.3 µs → 221.7 µs → 337.9 µs |
| `policy/800k/assess_artifacts` | 2.191 ms | 2.778 ms | -21.1% | 5 runs | 2.157 ms → 2.849 ms → 2.269 ms → 2.778 ms → 3.249 ms |
| `policy/800k/assess_point_x1000` | 4.175 ms | 3.986 ms | +4.7% | 5 runs | 2.774 ms → 4.584 ms → 3.986 ms → 2.974 ms → 4.833 ms |
| `policy/800k/assessor_new` | 692 µs | 792.8 µs | -12.7% | 5 runs | 596 µs → 898.4 µs → 655.3 µs → 792.8 µs → 1.098 ms |
| `policy/alias_roots/assess_points_x1` | 5.379 µs | 4.403 µs | +22.2% | 5 runs | 4.403 µs → 4.255 µs → 4.334 µs → 5.039 µs → 5.8 µs |
| `policy/alias_roots/assessor_new` | 109.6 µs | 104.6 µs | +4.8% | 5 runs | 108.3 µs → 99.51 µs → 104.6 µs → 92.91 µs → 129.6 µs |
| `policy/boundaries/assess_points_x100` | 14.48 ms | 9.672 ms | +49.7% | **Check slowdown** | 8.588 ms → 9.717 ms → 10.72 ms → 7.773 ms → 9.672 ms |
| `policy/boundaries/assessor_new` | 2.17 ms | 1.165 ms | +86.3% | **Check slowdown** | 1.165 ms → 1.18 ms → 1.155 ms → 1.152 ms → 1.803 ms |
| `policy/collection_members/assess_points_x100` | 100.3 µs | 62.61 µs | +60.3% | **Check slowdown** | 60.87 µs → 62.61 µs → 63.57 µs → 56.81 µs → 68.74 µs |
| `policy/collection_members/assessor_new` | 1.502 µs | 872.3 ns | +72.2% | **Check slowdown** | 943.4 ns → 858.7 ns → 872.3 ns → 826.3 ns → 933.9 ns |
| `policy/deep_nesting/assess_points_x1` | 4.004 µs | 4.163 µs | -3.8% | 5 runs | 3.938 µs → 5.936 µs → 4.163 µs → 4.039 µs → 6.561 µs |
| `policy/deep_nesting/assessor_new` | 28.53 µs | 28.42 µs | +0.4% | 5 runs | 27 µs → 33.63 µs → 28.42 µs → 28.36 µs → 36.91 µs |
| `policy/interactive/browse_1000_x10` | 2.063 ms | 1.819 ms | +13.4% | 5 runs | 1.819 ms → 1.738 ms → 1.895 ms → 1.697 ms → 2.38 ms |
| `policy/many_labels/assess_points_x1` | 2.565 ms | 1.394 ms | +83.9% | 5 runs | 1.126 ms → 1.506 ms → 1.232 ms → 1.394 ms → 2.997 ms |
| `policy/many_labels/assessor_new` | 8.136 ms | 6.274 ms | +29.7% | **Check slowdown** | 6.101 ms → 6.274 ms → 6.429 ms → 6.134 ms → 8.37 ms |
| `policy/multi_attach/assess_points_x1` | 19.27 µs | 18.19 µs | +6.0% | 5 runs | 18.19 µs → 17.59 µs → 18.28 µs → 15.45 µs → 21.36 µs |
| `policy/multi_attach/assessor_new` | 362.6 µs | 258.2 µs | +40.4% | 5 runs | 255.9 µs → 258.2 µs → 266.7 µs → 233 µs → 339.8 µs |
| `policy/nested_roots/assess_points_x1` | 5.672 µs | 4.249 µs | +33.5% | **Check slowdown** | 3.928 µs → 5.312 µs → 4.249 µs → 3.999 µs → 5.99 µs |
| `policy/nested_roots/assessor_new` | 50.52 µs | 52.56 µs | -3.9% | 5 runs | 48.05 µs → 57.07 µs → 51.63 µs → 52.56 µs → 72.95 µs |
| `policy/nested_worktrees/assess_top` | 526 ns | 532.5 ns | -1.2% | 5 runs | 478.8 ns → 617.3 ns → 532.5 ns → 524.9 ns → 697.2 ns |
| `policy/nested_worktrees/assessor_new` | 19.55 ms | 18.37 ms | +6.4% | 5 runs | 16.58 ms → 22.94 ms → 17.86 ms → 18.37 ms → 25.74 ms |
| `policy/registry_build` | 7.227 µs | 6.451 µs | +12.0% | 5 runs | 6.082 µs → 6.31 µs → 8.148 µs → 6.451 µs → 9.321 µs |
| `render_depth2/json` | 116.1 µs | 100.1 µs | +15.9% | 5 runs | 106.7 µs → 100.1 µs → 92.67 µs → 94.99 µs → 121.3 µs |
| `render_depth2/text` | 142.4 µs | 131.6 µs | +8.3% | 5 runs | 131.6 µs → 109.5 µs → 177.4 µs → 119.2 µs → 133.2 µs |
| `tui/100k/cursor_move_and_frame_200x60` | 810.9 µs | 530.2 µs | +53.0% | **Check slowdown** | — → — → — → — → 530.2 µs |
| `tui/100k/details_scroll_and_frame_200x60` | 499.8 µs | 874.6 µs | -42.9% | 1 run | — → — → — → — → 874.6 µs |
| `tui/100k/enter_and_leave` | 1.429 µs | 1.201 µs | +19.0% | 1 run | — → — → — → — → 1.201 µs |
| `tui/100k/global_search_name` | 2.047 ms | 2.233 ms | -8.3% | 1 run | — → — → — → — → 2.233 ms |
| `tui/100k/global_search_path` | 4.586 ms | 4.433 ms | +3.5% | 1 run | — → — → — → — → 4.433 ms |
| `tui/100k/largest_files_45mb` | 1.789 ms | 2.212 ms | -19.1% | 1 run | — → — → — → — → 2.212 ms |
| `tui/100k/rescan/capture_and_reconcile_100k` | 27.6 ms | 42.13 ms | -34.5% | 1 run | — → — → — → — → 42.13 ms |
| `tui/100k/rescan/capture_and_reconcile_10k` | 4.732 ms | 7.127 ms | -33.6% | 1 run | — → — → — → — → 7.127 ms |
| `tui/100k/rescan/path_only_carry_100k` | 29.81 ms | 40.12 ms | -25.7% | 1 run | — → — → — → — → 40.12 ms |
| `tui/100k/rescan/path_only_carry_10k` | 4.54 ms | 6.832 ms | -33.6% | 1 run | — → — → — → — → 6.832 ms |
| `tui/100k/select_toggle_sync_totals` | 821.9 ns | 851.2 ns | -3.4% | 1 run | — → — → — → — → 851.2 ns |
| `tui/100k/selection_local_unique_everything` | 4.725 ms | 6.167 ms | -23.4% | 1 run | — → — → — → — → 6.167 ms |
| `tui/1m/cursor_move_and_frame_200x60` | 731.7 µs | 796.5 µs | -8.1% | 1 run | — → — → — → — → 796.5 µs |
| `tui/1m/details_scroll_and_frame_200x60` | 678.1 µs | 828.6 µs | -18.2% | 1 run | — → — → — → — → 828.6 µs |
| `tui/1m/enter_and_leave` | 4.301 µs | 4.12 µs | +4.4% | 1 run | — → — → — → — → 4.12 µs |
| `tui/1m/global_search_name` | 10.17 ms | 10.75 ms | -5.4% | 1 run | — → — → — → — → 10.75 ms |
| `tui/1m/global_search_path` | 29.26 ms | 33.4 ms | -12.4% | 1 run | — → — → — → — → 33.4 ms |
| `tui/1m/largest_files_45mb` | 14.93 ms | 17.61 ms | -15.2% | 1 run | — → — → — → — → 17.61 ms |
| `tui/1m/rescan/capture_and_reconcile_100k` | 54.53 ms | 55.78 ms | -2.3% | 1 run | — → — → — → — → 55.78 ms |
| `tui/1m/rescan/capture_and_reconcile_10k` | 8.866 ms | 10.81 ms | -18.0% | 1 run | — → — → — → — → 10.81 ms |
| `tui/1m/rescan/path_only_carry_100k` | 53.86 ms | 66.5 ms | -19.0% | 1 run | — → — → — → — → 66.5 ms |
| `tui/1m/rescan/path_only_carry_10k` | 9.088 ms | 13.8 ms | -34.1% | 1 run | — → — → — → — → 13.8 ms |
| `tui/1m/select_toggle_sync_totals` | 507.9 ns | 628.5 ns | -19.2% | 1 run | — → — → — → — → 628.5 ns |
| `tui/1m/selection_local_unique_everything` | 61.97 ms | 67.91 ms | -8.7% | 1 run | — → — → — → — → 67.91 ms |
| `tui/500k/cursor_move_and_frame_200x60` | 684.8 µs | 931 µs | -26.4% | 1 run | — → — → — → — → 931 µs |
| `tui/500k/details_scroll_and_frame_200x60` | 647.5 µs | 868.6 µs | -25.5% | 1 run | — → — → — → — → 868.6 µs |
| `tui/500k/enter_and_leave` | 2.239 µs | 2.81 µs | -20.3% | 1 run | — → — → — → — → 2.81 µs |
| `tui/500k/global_search_name` | 5.393 ms | 6.633 ms | -18.7% | 1 run | — → — → — → — → 6.633 ms |
| `tui/500k/global_search_path` | 13.99 ms | 19.2 ms | -27.1% | 1 run | — → — → — → — → 19.2 ms |
| `tui/500k/largest_files_45mb` | 6.873 ms | 9.665 ms | -28.9% | 1 run | — → — → — → — → 9.665 ms |
| `tui/500k/rescan/capture_and_reconcile_100k` | 35.19 ms | 44.84 ms | -21.5% | 1 run | — → — → — → — → 44.84 ms |
| `tui/500k/rescan/capture_and_reconcile_10k` | 6.862 ms | 7.796 ms | -12.0% | 1 run | — → — → — → — → 7.796 ms |
| `tui/500k/rescan/path_only_carry_100k` | 36.68 ms | 42.28 ms | -13.3% | 1 run | — → — → — → — → 42.28 ms |
| `tui/500k/rescan/path_only_carry_10k` | 7.325 ms | 8.03 ms | -8.8% | 1 run | — → — → — → — → 8.03 ms |
| `tui/500k/select_toggle_sync_totals` | 490.6 ns | 636.3 ns | -22.9% | 1 run | — → — → — → — → 636.3 ns |
| `tui/500k/selection_local_unique_everything` | 28.15 ms | 34.38 ms | -18.1% | 1 run | — → — → — → — → 34.38 ms |
| `tui/review/add_matching_input` | 21.95 µs | 24.25 µs | -9.5% | 1 run | — → — → — → — → 24.25 µs |
| `tui/review/cached_return` | 125.7 ns | 151.3 ns | -16.9% | 1 run | — → — → — → — → 151.3 ns |
| `tui/review/cursor_and_frame` | 527.5 µs | 667.8 µs | -21.0% | 1 run | — → — → — → — → 667.8 µs |
| `tui/review/diagnostic_page_keys` | 122.6 ns | 147.2 ns | -16.7% | 1 run | — → — → — → — → 147.2 ns |
| `tui/review/filter_diagnostics` | 78.7 µs | 106.1 µs | -25.8% | 1 run | — → — → — → — → 106.1 µs |
| `tui/review/hard_link_accounting` | 4.143 ms | 4.607 ms | -10.1% | 1 run | — → — → — → — → 4.607 ms |
| `tui/review/list_failure_and_recovery` | 14.27 µs | 15.94 µs | -10.5% | 1 run | — → — → — → — → 15.94 µs |
| `tui/review/open_existing_scan_end_to_end` | 13.27 ms | 15.7 ms | -15.5% | 1 run | — → — → — → — → 15.7 ms |
| `tui/review/planner_only` | 14.83 ms | 16.98 ms | -12.7% | 1 run | — → — → — → — → 16.98 ms |
| `tui/review/prepare_and_publish` | 13.57 ms | 16.48 ms | -17.6% | 1 run | — → — → — → — → 16.48 ms |
| `tui/review/rescan_invalidation` | 3.682 µs | 4.231 µs | -13.0% | 1 run | — → — → — → — → 4.231 µs |
| `tui/review/resize_open_details` | 25.41 µs | 30.4 µs | -16.4% | 1 run | — → — → — → — → 30.4 µs |
| `tui/review/same_list_refresh` | 13.49 µs | 15.31 µs | -11.9% | 1 run | — → — → — → — → 15.31 µs |
| `tui/review/toggle_input` | 187.3 ns | 239.3 ns | -21.7% | 1 run | — → — → — → — → 239.3 ns |
| `tui/wide100k/cursor_move_and_frame_200x60` | 743.2 µs | 867.7 µs | -14.3% | 1 run | — → — → — → — → 867.7 µs |
| `tui/wide100k/listing_entries_allocated` | 1.37 ms | 1.483 ms | -7.6% | 1 run | — → — → — → — → 1.483 ms |
| `tui/wide100k/listing_entries_unique` | 1.338 ms | 1.545 ms | -13.4% | 1 run | — → — → — → — → 1.545 ms |
| `tui/wide100k/listing_kind_allocated` | 7.565 ms | 8.653 ms | -12.6% | 1 run | — → — → — → — → 8.653 ms |
| `tui/wide100k/listing_kind_unique` | 8.531 ms | 8.723 ms | -2.2% | 1 run | — → — → — → — → 8.723 ms |
| `tui/wide100k/listing_modified_allocated` | 3.66 ms | 3.706 ms | -1.3% | 1 run | — → — → — → — → 3.706 ms |
| `tui/wide100k/listing_modified_unique` | 3.3 ms | 3.665 ms | -10.0% | 1 run | — → — → — → — → 3.665 ms |
| `tui/wide100k/listing_name_allocated` | 1.408 ms | 1.485 ms | -5.1% | 1 run | — → — → — → — → 1.485 ms |
| `tui/wide100k/listing_name_unique` | 1.335 ms | 1.51 ms | -11.6% | 1 run | — → — → — → — → 1.51 ms |
| `tui/wide100k/listing_size_allocated` | 3.324 ms | 3.943 ms | -15.7% | 1 run | — → — → — → — → 3.943 ms |
| `tui/wide100k/listing_size_unique` | 3.233 ms | 3.633 ms | -11.0% | 1 run | — → — → — → — → 3.633 ms |
| `tui/wide100k/local_filter_keystroke` | 6.95 ms | 7.404 ms | -6.1% | 1 run | — → — → — → — → 7.404 ms |
| `tui/wide100k/open_dir` | 3.523 ms | 4.115 ms | -14.4% | 1 run | — → — → — → — → 4.115 ms |
