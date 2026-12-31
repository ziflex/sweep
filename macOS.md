## Sweep performance · macOS 15 arm64

`55759db3658d` · 2026-12-31T15:01:13+00:00 · Apple M1 (Virtual) (3 CPUs) · rustc 1.100.1 (20ddd0171 2026-11-25)

175 measured, 66 compared, **29 possible slowdowns**. Build and discovery took 219.56 s, measurements took 276.14 s.

Recent matching main runs (oldest first) — `0a3e307b5f49` (2026-12-24), `939d0f93e192` (2026-12-25), `3aa2279323ea` (2026-12-27), `5b6734ba0d96` (2026-12-27)

### Review these changes

- plan/competing/build +73.8% (5.525 ms → 9.605 ms)
- plan/hard_links/json +37.9% (107.4 µs → 148.2 µs)
- plan/home_diagnostics/build +62.5% (2.818 ms → 4.581 ms)
- plan/home_diagnostics/full_json +27.9% (7.745 ms → 9.909 ms)
- plan/home_diagnostics/limited_report +43.4% (41.27 µs → 59.18 µs)
- plan/home_diagnostics/limited_text +61.0% (25.2 µs → 40.56 µs)
- plan/no_candidates/build +39.9% (6.608 µs → 9.247 µs)
- policy/100k/assess_point_x1000 +60.0% (918.7 µs → 1.47 ms)
- policy/100k/assessor_new +37.6% (76.91 µs → 105.8 µs)
- policy/400k/assess_artifacts +51.2% (784.4 µs → 1.186 ms)
- policy/400k/assess_point_x1000 +68.2% (2.496 ms → 4.197 ms)
- policy/400k/assessor_new +52.2% (222 µs → 337.9 µs)
- policy/800k/assessor_new +51.6% (724.1 µs → 1.098 ms)
- policy/alias_roots/assess_points_x1 +32.8% (4.369 µs → 5.8 µs)
- policy/alias_roots/assessor_new +27.0% (102 µs → 129.6 µs)
- policy/boundaries/assessor_new +55.5% (1.16 ms → 1.803 ms)
- policy/deep_nesting/assess_points_x1 +60.0% (4.101 µs → 6.561 µs)
- policy/deep_nesting/assessor_new +30.0% (28.39 µs → 36.91 µs)
- policy/interactive/browse_1000_x10 +33.8% (1.779 ms → 2.38 ms)
- policy/many_labels/assess_points_x1 +128.3% (1.313 ms → 2.997 ms)
- policy/many_labels/assessor_new +34.9% (6.204 ms → 8.37 ms)
- policy/multi_attach/assess_points_x1 +19.4% (17.89 µs → 21.36 µs)
- policy/multi_attach/assessor_new +32.2% (257.1 µs → 339.8 µs)
- policy/nested_roots/assess_points_x1 +45.2% (4.124 µs → 5.99 µs)
- policy/nested_roots/assessor_new +40.0% (52.1 µs → 72.95 µs)
- policy/nested_worktrees/assess_top +31.9% (528.7 ns → 697.2 ns)
- policy/nested_worktrees/assessor_new +42.1% (18.12 ms → 25.74 ms)
- policy/registry_build +46.1% (6.38 µs → 9.321 µs)
- render_depth2/json +24.3% (97.56 µs → 121.3 µs)

Lower is faster. Review increases of at least 15% that clear the uncertainty and historical variability checks. Timing is advisory.

| Benchmark | Median | Reference | Change | Evidence | Prior medians, oldest first |
|---|---:|---:|---:|---|---|
| `classify/100k/analysis` | 13.36 ms | — | — | No comparable baseline | — → — → — → — |
| `classify/100k/cancel_before_start` | 31.98 µs | — | — | No comparable baseline | — → — → — → — |
| `classify/100k/classify` | 4.739 ms | — | — | No comparable baseline | — → — → — → — |
| `classify/100k/contributors_inferred` | 12.87 µs | — | — | No comparable baseline | — → — → — → — |
| `classify/100k/effective_lookup_x1000` | 130.3 µs | — | — | No comparable baseline | — → — → — → — |
| `classify/100k/grouped_report` | 3.615 µs | — | — | No comparable baseline | — → — → — → — |
| `classify/100k/grouped_report_filtered` | 5.491 µs | — | — | No comparable baseline | — → — → — → — |
| `classify/100k/summary` | 4.58 ms | — | — | No comparable baseline | — → — → — → — |
| `classify/400k/analysis` | 70.31 ms | — | — | No comparable baseline | — → — → — → — |
| `classify/400k/cancel_before_start` | 30.49 µs | — | — | No comparable baseline | — → — → — → — |
| `classify/400k/classify` | 22.63 ms | — | — | No comparable baseline | — → — → — → — |
| `classify/400k/contributors_inferred` | 66.13 µs | — | — | No comparable baseline | — → — → — → — |
| `classify/400k/effective_lookup_x1000` | 169.2 µs | — | — | No comparable baseline | — → — → — → — |
| `classify/400k/grouped_report` | 11.85 µs | — | — | No comparable baseline | — → — → — → — |
| `classify/400k/grouped_report_filtered` | 14.82 µs | — | — | No comparable baseline | — → — → — → — |
| `classify/400k/summary` | 27.76 ms | — | — | No comparable baseline | — → — → — → — |
| `classify/800k/analysis` | 137.1 ms | — | — | No comparable baseline | — → — → — → — |
| `classify/800k/cancel_before_start` | 26.07 µs | — | — | No comparable baseline | — → — → — → — |
| `classify/800k/classify` | 38.76 ms | — | — | No comparable baseline | — → — → — → — |
| `classify/800k/contributors_inferred` | 203.7 µs | — | — | No comparable baseline | — → — → — → — |
| `classify/800k/effective_lookup_x1000` | 187.4 µs | — | — | No comparable baseline | — → — → — → — |
| `classify/800k/grouped_report` | 30.39 µs | — | — | No comparable baseline | — → — → — → — |
| `classify/800k/grouped_report_filtered` | 44.76 µs | — | — | No comparable baseline | — → — → — → — |
| `classify/800k/summary` | 57.28 ms | — | — | No comparable baseline | — → — → — → — |
| `classify/explorer/artifacts_regroup` | 28.15 µs | — | — | No comparable baseline | — → — → — → — |
| `classify/explorer/artifacts_unclassified_toggle` | 13.71 µs | — | — | No comparable baseline | — → — → — → — |
| `classify/explorer/artifacts_view_frame_200x60` | 249.8 µs | — | — | No comparable baseline | — → — → — → — |
| `classify/explorer/explorer_frame_with_labels_200x60` | 297.4 µs | — | — | No comparable baseline | — → — → — → — |
| `classify/explorer/listing_ecosystem_filter` | 909.5 µs | — | — | No comparable baseline | — → — → — → — |
| `classify/explorer/listing_no_label_filter` | 126 µs | — | — | No comparable baseline | — → — → — → — |
| `classify/explorer/listing_unclassified_filter` | 991.8 µs | — | — | No comparable baseline | — → — → — → — |
| `classify/locations/broad_home` | 632.3 µs | — | — | No comparable baseline | — → — → — → — |
| `classify/locations/narrow_dir_root` | 39.21 µs | — | — | No comparable baseline | — → — → — → — |
| `classify/locations/narrow_file_root` | 37.17 µs | — | — | No comparable baseline | — → — → — → — |
| `classify/locations/overlapping_roots` | 2.338 ms | — | — | No comparable baseline | — → — → — → — |
| `classify/locations/wildcard_var_folders` | 2.953 ms | — | — | No comparable baseline | — → — → — → — |
| `classify/nested/analysis` | 52.19 ms | — | — | No comparable baseline | — → — → — → — |
| `classify/nested/classify` | 7.076 ms | — | — | No comparable baseline | — → — → — → — |
| `classify/nested/contributors_inferred` | 681.7 µs | — | — | No comparable baseline | — → — → — → — |
| `classify/nested/grouped_report_filtered_by_confidence` | 296.5 µs | — | — | No comparable baseline | — → — → — → — |
| `classify/nested/grouped_report_filtered_by_ecosystem` | 267.7 µs | — | — | No comparable baseline | — → — → — → — |
| `classify/nested/grouped_report_filtered_by_kind` | 290.6 µs | — | — | No comparable baseline | — → — → — → — |
| `classify/nested/grouped_report_filtered_by_location` | 298.4 µs | — | — | No comparable baseline | — → — → — → — |
| `classify/nested/summary` | 29.59 ms | — | — | No comparable baseline | — → — → — → — |
| `classify/wide/child_tags` | 60.04 µs | — | — | No comparable baseline | — → — → — → — |
| `classify/wide/classify` | 208.7 µs | — | — | No comparable baseline | — → — → — → — |
| `darwin_scan/Bulk/1` | 21.29 ms | 29.26 ms | -27.2% | 4 runs | 27.21 ms → 27.96 ms → 33.24 ms → 30.56 ms |
| `darwin_scan/Bulk/8` | 6.28 ms | 21.11 ms | -70.2% | 4 runs | 21.95 ms → 19.56 ms → 20.27 ms → 31.39 ms |
| `darwin_scan/Fstatat/1` | 26.11 ms | 35.27 ms | -26.0% | 4 runs | 27.15 ms → 42.08 ms → 37.28 ms → 33.26 ms |
| `darwin_scan/Fstatat/8` | 13.09 ms | 24.33 ms | -46.2% | 4 runs | 25.58 ms → 23.08 ms → 16.58 ms → 34.83 ms |
| `engine/workers/1` | 5.239 ms | 15.86 ms | -67.0% | 4 runs | 9.785 ms → 15.29 ms → 35.4 ms → 16.43 ms |
| `engine/workers/16` | 8.598 ms | 15 ms | -42.7% | 4 runs | 30.14 ms → 12.58 ms → 14.96 ms → 15.05 ms |
| `engine/workers/4` | 8.554 ms | 20.32 ms | -57.9% | 4 runs | 45.08 ms → 13.98 ms → 14.17 ms → 26.46 ms |
| `finalize/files_top50` | 5.108 ms | 5.068 ms | +0.8% | 4 runs | 5.395 ms → 4.74 ms → 4.558 ms → 6.511 ms |
| `finalize/finish` | 2.621 ms | 2.88 ms | -9.0% | 4 runs | 3.047 ms → 2.679 ms → 2.714 ms → 3.541 ms |
| `finalize/finish_with_mounts` | 2.924 ms | 2.872 ms | +1.8% | 4 runs | 3.355 ms → 2.551 ms → 2.761 ms → 2.983 ms |
| `finalize/report_depth2_json` | 104.3 µs | 123.8 µs | -15.7% | 4 runs | 126.2 µs → 124.2 µs → 108.5 µs → 123.3 µs |
| `overlapping_roots/nested` | 6.247 ms | 5.974 ms | +4.6% | 4 runs | 5.548 ms → 5.865 ms → 6.082 ms → 6.523 ms |
| `overlapping_roots/single` | 4.146 ms | 5.761 ms | -28.0% | 4 runs | 6.019 ms → 5.504 ms → 4.522 ms → 7.544 ms |
| `plan/aliases/build` | 216.4 µs | 195.1 µs | +10.9% | 4 runs | 238.1 µs → 159.1 µs → 203.4 µs → 186.8 µs |
| `plan/competing/build` | 9.605 ms | 5.525 ms | +73.8% | **Check slowdown** | 6.796 ms → 5.148 ms → 5.584 ms → 5.465 ms |
| `plan/hard_links/build` | 7.744 ms | 7.326 ms | +5.7% | 4 runs | 8.414 ms → 6.473 ms → 7.978 ms → 6.674 ms |
| `plan/hard_links/interrupt` | 4.294 ms | 4.254 ms | +0.9% | 4 runs | 4.243 ms → 3.21 ms → 4.265 ms → 4.475 ms |
| `plan/hard_links/json` | 148.2 µs | 107.4 µs | +37.9% | **Check slowdown** | 133.2 µs → 104.3 µs → 110.6 µs → 102.5 µs |
| `plan/hard_links/report` | 2.619 ms | 2.044 ms | +28.1% | 4 runs | 2.106 ms → 1.735 ms → 2.158 ms → 1.982 ms |
| `plan/hard_links/select_all_clear` | 343.8 ns | 372.3 ns | -7.7% | 4 runs | 413.7 ns → 311.7 ns → 396 ns → 348.6 ns |
| `plan/hard_links/selection_totals` | 1.617 ms | 1.946 ms | -16.9% | 4 runs | 2.224 ms → 1.813 ms → 2.063 ms → 1.83 ms |
| `plan/hard_links/text` | 54.45 µs | 44.54 µs | +22.3% | 4 runs | 43.96 µs → 36.36 µs → 45.11 µs → 50.98 µs |
| `plan/home_diagnostics/build` | 4.581 ms | 2.818 ms | +62.5% | **Check slowdown** | 3.119 ms → 3.222 ms → 2.515 ms → 2.517 ms |
| `plan/home_diagnostics/full_json` | 9.909 ms | 7.745 ms | +27.9% | **Check slowdown** | 7.609 ms → 7.881 ms → 10.78 ms → 7.457 ms |
| `plan/home_diagnostics/full_report` | 4.433 ms | 4.208 ms | +5.4% | 4 runs | 3.477 ms → 3.461 ms → 4.993 ms → 4.938 ms |
| `plan/home_diagnostics/limited_json` | 97.47 µs | 88.16 µs | +10.6% | 4 runs | 78.49 µs → 64.81 µs → 97.82 µs → 136.4 µs |
| `plan/home_diagnostics/limited_report` | 59.18 µs | 41.27 µs | +43.4% | **Check slowdown** | 40.07 µs → 38.56 µs → 42.47 µs → 59.21 µs |
| `plan/home_diagnostics/limited_text` | 40.56 µs | 25.2 µs | +61.0% | **Check slowdown** | 22.45 µs → 24.22 µs → 29.24 µs → 26.17 µs |
| `plan/nested_units/build` | 72.28 µs | 66.42 µs | +8.8% | 4 runs | 82.61 µs → 52.71 µs → 63.25 µs → 69.6 µs |
| `plan/no_candidates/build` | 9.247 µs | 6.608 µs | +39.9% | **Check slowdown** | 8.364 µs → 6.791 µs → 6.424 µs → 6.39 µs |
| `plan/workspace/build` | 1.01 ms | 1.004 ms | +0.6% | 4 runs | 1.111 ms → 890.1 µs → 905.7 µs → 1.103 ms |
| `plan/workspace/interrupt` | 766.5 µs | 703.4 µs | +9.0% | 4 runs | 711.8 µs → 586.3 µs → 694.9 µs → 820 µs |
| `plan/workspace/json` | 1.134 ms | 1.04 ms | +9.1% | 4 runs | 1.195 ms → 912.1 µs → 1.079 ms → 1 ms |
| `plan/workspace/report` | 252.9 µs | 254.1 µs | -0.5% | 4 runs | 280.9 µs → 210.4 µs → 266.5 µs → 241.8 µs |
| `plan/workspace/select_all_clear` | 2.899 µs | 2.661 µs | +9.0% | 4 runs | 3.244 µs → 2.338 µs → 2.718 µs → 2.604 µs |
| `plan/workspace/selection_totals` | 2.484 µs | 2.837 µs | -12.4% | 4 runs | 3.342 µs → 2.285 µs → 3.105 µs → 2.569 µs |
| `plan/workspace/text` | 392.1 µs | 410.6 µs | -4.5% | 4 runs | 453.8 µs → 347.2 µs → 429.2 µs → 392 µs |
| `policy/100k/assess_artifacts` | 385.1 µs | 306.1 µs | +25.8% | 4 runs | 218.7 µs → 325.6 µs → 294.9 µs → 317.3 µs |
| `policy/100k/assess_point_x1000` | 1.47 ms | 918.7 µs | +60.0% | **Check slowdown** | 691.9 µs → 1.168 ms → 796.5 µs → 1.041 ms |
| `policy/100k/assessor_new` | 105.8 µs | 76.91 µs | +37.6% | **Check slowdown** | 64.68 µs → 74.7 µs → 79.12 µs → 90.85 µs |
| `policy/400k/assess_artifacts` | 1.186 ms | 784.4 µs | +51.2% | **Check slowdown** | 600 µs → 963.5 µs → 775.7 µs → 793.1 µs |
| `policy/400k/assess_point_x1000` | 4.197 ms | 2.496 ms | +68.2% | **Check slowdown** | 1.732 ms → 3.054 ms → 2.772 ms → 2.219 ms |
| `policy/400k/assessor_new` | 337.9 µs | 222 µs | +52.2% | **Check slowdown** | 175.4 µs → 276.1 µs → 222.3 µs → 221.7 µs |
| `policy/800k/assess_artifacts` | 3.249 ms | 2.523 ms | +28.8% | 4 runs | 2.157 ms → 2.849 ms → 2.269 ms → 2.778 ms |
| `policy/800k/assess_point_x1000` | 4.833 ms | 3.48 ms | +38.9% | 4 runs | 2.774 ms → 4.584 ms → 3.986 ms → 2.974 ms |
| `policy/800k/assessor_new` | 1.098 ms | 724.1 µs | +51.6% | **Check slowdown** | 596 µs → 898.4 µs → 655.3 µs → 792.8 µs |
| `policy/alias_roots/assess_points_x1` | 5.8 µs | 4.369 µs | +32.8% | **Check slowdown** | 4.403 µs → 4.255 µs → 4.334 µs → 5.039 µs |
| `policy/alias_roots/assessor_new` | 129.6 µs | 102 µs | +27.0% | **Check slowdown** | 108.3 µs → 99.51 µs → 104.6 µs → 92.91 µs |
| `policy/boundaries/assess_points_x100` | 9.672 ms | 9.152 ms | +5.7% | 4 runs | 8.588 ms → 9.717 ms → 10.72 ms → 7.773 ms |
| `policy/boundaries/assessor_new` | 1.803 ms | 1.16 ms | +55.5% | **Check slowdown** | 1.165 ms → 1.18 ms → 1.155 ms → 1.152 ms |
| `policy/collection_members/assess_points_x100` | 68.74 µs | 61.74 µs | +11.3% | 4 runs | 60.87 µs → 62.61 µs → 63.57 µs → 56.81 µs |
| `policy/collection_members/assessor_new` | 933.9 ns | 865.5 ns | +7.9% | 4 runs | 943.4 ns → 858.7 ns → 872.3 ns → 826.3 ns |
| `policy/deep_nesting/assess_points_x1` | 6.561 µs | 4.101 µs | +60.0% | **Check slowdown** | 3.938 µs → 5.936 µs → 4.163 µs → 4.039 µs |
| `policy/deep_nesting/assessor_new` | 36.91 µs | 28.39 µs | +30.0% | **Check slowdown** | 27 µs → 33.63 µs → 28.42 µs → 28.36 µs |
| `policy/interactive/browse_1000_x10` | 2.38 ms | 1.779 ms | +33.8% | **Check slowdown** | 1.819 ms → 1.738 ms → 1.895 ms → 1.697 ms |
| `policy/many_labels/assess_points_x1` | 2.997 ms | 1.313 ms | +128.3% | **Check slowdown** | 1.126 ms → 1.506 ms → 1.232 ms → 1.394 ms |
| `policy/many_labels/assessor_new` | 8.37 ms | 6.204 ms | +34.9% | **Check slowdown** | 6.101 ms → 6.274 ms → 6.429 ms → 6.134 ms |
| `policy/multi_attach/assess_points_x1` | 21.36 µs | 17.89 µs | +19.4% | **Check slowdown** | 18.19 µs → 17.59 µs → 18.28 µs → 15.45 µs |
| `policy/multi_attach/assessor_new` | 339.8 µs | 257.1 µs | +32.2% | **Check slowdown** | 255.9 µs → 258.2 µs → 266.7 µs → 233 µs |
| `policy/nested_roots/assess_points_x1` | 5.99 µs | 4.124 µs | +45.2% | **Check slowdown** | 3.928 µs → 5.312 µs → 4.249 µs → 3.999 µs |
| `policy/nested_roots/assessor_new` | 72.95 µs | 52.1 µs | +40.0% | **Check slowdown** | 48.05 µs → 57.07 µs → 51.63 µs → 52.56 µs |
| `policy/nested_worktrees/assess_top` | 697.2 ns | 528.7 ns | +31.9% | **Check slowdown** | 478.8 ns → 617.3 ns → 532.5 ns → 524.9 ns |
| `policy/nested_worktrees/assessor_new` | 25.74 ms | 18.12 ms | +42.1% | **Check slowdown** | 16.58 ms → 22.94 ms → 17.86 ms → 18.37 ms |
| `policy/registry_build` | 9.321 µs | 6.38 µs | +46.1% | **Check slowdown** | 6.082 µs → 6.31 µs → 8.148 µs → 6.451 µs |
| `render_depth2/json` | 121.3 µs | 97.56 µs | +24.3% | **Check slowdown** | 106.7 µs → 100.1 µs → 92.67 µs → 94.99 µs |
| `render_depth2/text` | 133.2 µs | 125.4 µs | +6.2% | 4 runs | 131.6 µs → 109.5 µs → 177.4 µs → 119.2 µs |
| `tui/100k/cursor_move_and_frame_200x60` | 530.2 µs | — | — | No comparable baseline | — → — → — → — |
| `tui/100k/details_scroll_and_frame_200x60` | 874.6 µs | — | — | No comparable baseline | — → — → — → — |
| `tui/100k/enter_and_leave` | 1.201 µs | — | — | No comparable baseline | — → — → — → — |
| `tui/100k/global_search_name` | 2.233 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/100k/global_search_path` | 4.433 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/100k/largest_files_45mb` | 2.212 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/100k/rescan/capture_and_reconcile_100k` | 42.13 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/100k/rescan/capture_and_reconcile_10k` | 7.127 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/100k/rescan/path_only_carry_100k` | 40.12 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/100k/rescan/path_only_carry_10k` | 6.832 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/100k/select_toggle_sync_totals` | 851.2 ns | — | — | No comparable baseline | — → — → — → — |
| `tui/100k/selection_local_unique_everything` | 6.167 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/1m/cursor_move_and_frame_200x60` | 796.5 µs | — | — | No comparable baseline | — → — → — → — |
| `tui/1m/details_scroll_and_frame_200x60` | 828.6 µs | — | — | No comparable baseline | — → — → — → — |
| `tui/1m/enter_and_leave` | 4.12 µs | — | — | No comparable baseline | — → — → — → — |
| `tui/1m/global_search_name` | 10.75 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/1m/global_search_path` | 33.4 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/1m/largest_files_45mb` | 17.61 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/1m/rescan/capture_and_reconcile_100k` | 55.78 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/1m/rescan/capture_and_reconcile_10k` | 10.81 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/1m/rescan/path_only_carry_100k` | 66.5 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/1m/rescan/path_only_carry_10k` | 13.8 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/1m/select_toggle_sync_totals` | 628.5 ns | — | — | No comparable baseline | — → — → — → — |
| `tui/1m/selection_local_unique_everything` | 67.91 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/500k/cursor_move_and_frame_200x60` | 931 µs | — | — | No comparable baseline | — → — → — → — |
| `tui/500k/details_scroll_and_frame_200x60` | 868.6 µs | — | — | No comparable baseline | — → — → — → — |
| `tui/500k/enter_and_leave` | 2.81 µs | — | — | No comparable baseline | — → — → — → — |
| `tui/500k/global_search_name` | 6.633 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/500k/global_search_path` | 19.2 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/500k/largest_files_45mb` | 9.665 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/500k/rescan/capture_and_reconcile_100k` | 44.84 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/500k/rescan/capture_and_reconcile_10k` | 7.796 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/500k/rescan/path_only_carry_100k` | 42.28 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/500k/rescan/path_only_carry_10k` | 8.03 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/500k/select_toggle_sync_totals` | 636.3 ns | — | — | No comparable baseline | — → — → — → — |
| `tui/500k/selection_local_unique_everything` | 34.38 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/review/add_matching_input` | 24.25 µs | — | — | No comparable baseline | — → — → — → — |
| `tui/review/cached_return` | 151.3 ns | — | — | No comparable baseline | — → — → — → — |
| `tui/review/cursor_and_frame` | 667.8 µs | — | — | No comparable baseline | — → — → — → — |
| `tui/review/diagnostic_page_keys` | 147.2 ns | — | — | No comparable baseline | — → — → — → — |
| `tui/review/filter_diagnostics` | 106.1 µs | — | — | No comparable baseline | — → — → — → — |
| `tui/review/hard_link_accounting` | 4.607 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/review/list_failure_and_recovery` | 15.94 µs | — | — | No comparable baseline | — → — → — → — |
| `tui/review/open_existing_scan_end_to_end` | 15.7 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/review/planner_only` | 16.98 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/review/prepare_and_publish` | 16.48 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/review/rescan_invalidation` | 4.231 µs | — | — | No comparable baseline | — → — → — → — |
| `tui/review/resize_open_details` | 30.4 µs | — | — | No comparable baseline | — → — → — → — |
| `tui/review/same_list_refresh` | 15.31 µs | — | — | No comparable baseline | — → — → — → — |
| `tui/review/toggle_input` | 239.3 ns | — | — | No comparable baseline | — → — → — → — |
| `tui/wide100k/cursor_move_and_frame_200x60` | 867.7 µs | — | — | No comparable baseline | — → — → — → — |
| `tui/wide100k/listing_entries_allocated` | 1.483 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/wide100k/listing_entries_unique` | 1.545 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/wide100k/listing_kind_allocated` | 8.653 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/wide100k/listing_kind_unique` | 8.723 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/wide100k/listing_modified_allocated` | 3.706 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/wide100k/listing_modified_unique` | 3.665 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/wide100k/listing_name_allocated` | 1.485 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/wide100k/listing_name_unique` | 1.51 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/wide100k/listing_size_allocated` | 3.943 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/wide100k/listing_size_unique` | 3.633 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/wide100k/local_filter_keystroke` | 7.404 ms | — | — | No comparable baseline | — → — → — → — |
| `tui/wide100k/open_dir` | 4.115 ms | — | — | No comparable baseline | — → — → — → — |
