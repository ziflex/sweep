## Sweep performance · macOS 15 arm64

`5b6734ba0d96` · 2026-12-27T14:03:45+00:00 · Apple M1 (Virtual) (3 CPUs) · rustc 1.100.1 (20ddd0171 2026-11-25)

175 measured, 175 compared, **23 possible slowdowns**. Build and discovery took 214.51 s, measurements took 273.27 s.

Recent matching main runs (oldest first) — `0a3e307b5f49` (2026-12-24), `939d0f93e192` (2026-12-25), `3aa2279323ea` (2026-12-27)

### Review these changes

- darwin_scan/Bulk/8 +54.8% (20.27 ms → 31.39 ms)
- darwin_scan/Fstatat/8 +50.9% (23.08 ms → 34.83 ms)
- engine/workers/4 +86.7% (14.17 ms → 26.46 ms)
- finalize/files_top50 +37.3% (4.74 ms → 6.511 ms)
- plan/home_diagnostics/full_report +42.0% (3.477 ms → 4.938 ms)
- plan/home_diagnostics/limited_json +73.7% (78.49 µs → 136.4 µs)
- plan/home_diagnostics/limited_report +47.8% (40.07 µs → 59.21 µs)
- policy/800k/assess_artifacts +22.4% (2.269 ms → 2.778 ms)
- tui/1m/details_scroll_and_frame_200x60 +43.4% (656.1 µs → 940.8 µs)
- tui/1m/global_search_name +51.6% (9.878 ms → 14.98 ms)
- tui/1m/global_search_path +37.1% (30.46 ms → 41.76 ms)
- tui/1m/largest_files_45mb +40.5% (15.31 ms → 21.51 ms)
- tui/1m/rescan/capture_and_reconcile_100k +42.5% (45.75 ms → 65.17 ms)
- tui/1m/rescan/capture_and_reconcile_10k +66.8% (8.765 ms → 14.62 ms)
- tui/1m/rescan/path_only_carry_100k +33.2% (50.11 ms → 66.76 ms)
- tui/1m/rescan/path_only_carry_10k +53.5% (8.905 ms → 13.67 ms)
- tui/1m/selection_local_unique_everything +24.5% (57.07 ms → 71.04 ms)
- tui/wide100k/cursor_move_and_frame_200x60 +50.6% (692.3 µs → 1.043 ms)
- tui/wide100k/listing_entries_allocated +16.0% (1.185 ms → 1.375 ms)
- tui/wide100k/listing_modified_allocated +31.2% (3.427 ms → 4.495 ms)
- tui/wide100k/listing_name_unique +31.2% (1.205 ms → 1.581 ms)
- tui/wide100k/listing_size_allocated +16.7% (3.059 ms → 3.569 ms)
- tui/wide100k/listing_size_unique +38.4% (3.055 ms → 4.227 ms)

Lower is faster. Review increases of at least 15% that clear the uncertainty and historical variability checks. Timing is advisory.

| Benchmark | Median | Reference | Change | Evidence | Prior medians, oldest first |
|---|---:|---:|---:|---|---|
| `classify/100k/analysis` | 11.79 ms | 13.69 ms | -13.9% | 3 runs | 13.73 ms → 11.79 ms → 13.69 ms |
| `classify/100k/cancel_before_start` | 20.93 µs | 21.27 µs | -1.6% | 3 runs | 24.02 µs → 18.05 µs → 21.27 µs |
| `classify/100k/classify` | 4.453 ms | 4.364 ms | +2.0% | 3 runs | 4.817 ms → 3.615 ms → 4.364 ms |
| `classify/100k/contributors_inferred` | 11.48 µs | 11.06 µs | +3.8% | 3 runs | 11.68 µs → 9.534 µs → 11.06 µs |
| `classify/100k/effective_lookup_x1000` | 96.37 µs | 84.08 µs | +14.6% | 3 runs | 111.3 µs → 76.52 µs → 84.08 µs |
| `classify/100k/grouped_report` | 3.13 µs | 3.506 µs | -10.7% | 3 runs | 3.582 µs → 3.506 µs → 3.259 µs |
| `classify/100k/grouped_report_filtered` | 4.424 µs | 4.419 µs | +0.1% | 3 runs | 4.696 µs → 4.224 µs → 4.419 µs |
| `classify/100k/summary` | 4.048 ms | 4.185 ms | -3.3% | 3 runs | 4.185 ms → 4.292 ms → 3.934 ms |
| `classify/400k/analysis` | 43.06 ms | 46.74 ms | -7.9% | 3 runs | 46.74 ms → 39.92 ms → 49.31 ms |
| `classify/400k/cancel_before_start` | 23.35 µs | 25.39 µs | -8.0% | 3 runs | 25.39 µs → 27.24 µs → 24.2 µs |
| `classify/400k/classify` | 15.54 ms | 12.85 ms | +20.9% | 3 runs | 13.1 ms → 10.42 ms → 12.85 ms |
| `classify/400k/contributors_inferred` | 38.29 µs | 47.64 µs | -19.6% | 3 runs | 47.64 µs → 44.98 µs → 66.6 µs |
| `classify/400k/effective_lookup_x1000` | 202.4 µs | 149.1 µs | +35.7% | 3 runs | 163.6 µs → 147 µs → 149.1 µs |
| `classify/400k/grouped_report` | 7.837 µs | 8.918 µs | -12.1% | 3 runs | 9.177 µs → 7.788 µs → 8.918 µs |
| `classify/400k/grouped_report_filtered` | 11.2 µs | 10.99 µs | +1.9% | 3 runs | 13.17 µs → 10.27 µs → 10.99 µs |
| `classify/400k/summary` | 21.07 ms | 16.77 ms | +25.6% | 3 runs | 21.45 ms → 15.18 ms → 16.77 ms |
| `classify/800k/analysis` | 125.2 ms | 122.7 ms | +2.0% | 3 runs | 124.2 ms → 92.58 ms → 122.7 ms |
| `classify/800k/cancel_before_start` | 25.58 µs | 23.76 µs | +7.7% | 3 runs | 30.34 µs → 23.76 µs → 20.02 µs |
| `classify/800k/classify` | 34 ms | 33.57 ms | +1.3% | 3 runs | 33.85 ms → 30.69 ms → 33.57 ms |
| `classify/800k/contributors_inferred` | 173.3 µs | 143.3 µs | +21.0% | 3 runs | 143.3 µs → 134.7 µs → 148.6 µs |
| `classify/800k/effective_lookup_x1000` | 203.8 µs | 165.5 µs | +23.1% | 3 runs | 191.7 µs → 149.6 µs → 165.5 µs |
| `classify/800k/grouped_report` | 29.68 µs | 28.83 µs | +2.9% | 3 runs | 31.12 µs → 24.82 µs → 28.83 µs |
| `classify/800k/grouped_report_filtered` | 45.17 µs | 38.36 µs | +17.8% | 3 runs | 38.36 µs → 37.75 µs → 40.89 µs |
| `classify/800k/summary` | 47.4 ms | 46.87 ms | +1.1% | 3 runs | 46.87 ms → 38.23 ms → 53.35 ms |
| `classify/explorer/artifacts_regroup` | 26.36 µs | 30.02 µs | -12.2% | 3 runs | 31.5 µs → 30.02 µs → 27.02 µs |
| `classify/explorer/artifacts_unclassified_toggle` | 14 µs | 15.71 µs | -10.9% | 3 runs | 16.52 µs → 15.71 µs → 14.31 µs |
| `classify/explorer/artifacts_view_frame_200x60` | 272.2 µs | 270 µs | +0.8% | 3 runs | 270 µs → 289.7 µs → 232.2 µs |
| `classify/explorer/explorer_frame_with_labels_200x60` | 366.7 µs | 314.1 µs | +16.7% | 3 runs | 311.7 µs → 314.1 µs → 319.7 µs |
| `classify/explorer/listing_ecosystem_filter` | 979.8 µs | 1.016 ms | -3.6% | 3 runs | 957.2 µs → 1.016 ms → 1.056 ms |
| `classify/explorer/listing_no_label_filter` | 140.4 µs | 121.4 µs | +15.7% | 3 runs | 121.4 µs → 117.1 µs → 128.4 µs |
| `classify/explorer/listing_unclassified_filter` | 1.052 ms | 946.2 µs | +11.2% | 3 runs | 888.7 µs → 1.016 ms → 946.2 µs |
| `classify/locations/broad_home` | 767.8 µs | 670.6 µs | +14.5% | 3 runs | 577 µs → 670.6 µs → 695.2 µs |
| `classify/locations/narrow_dir_root` | 42.37 µs | 48.28 µs | -12.2% | 3 runs | 38.88 µs → 49.53 µs → 48.28 µs |
| `classify/locations/narrow_file_root` | 44.23 µs | 43.64 µs | +1.3% | 3 runs | 40.12 µs → 50.94 µs → 43.64 µs |
| `classify/locations/overlapping_roots` | 2.182 ms | 2.159 ms | +1.1% | 3 runs | 1.906 ms → 2.159 ms → 2.3 ms |
| `classify/locations/wildcard_var_folders` | 3.232 ms | 3.173 ms | +1.8% | 3 runs | 2.88 ms → 3.173 ms → 3.817 ms |
| `classify/nested/analysis` | 44.6 ms | 53.42 ms | -16.5% | 3 runs | 55.65 ms → 50.99 ms → 53.42 ms |
| `classify/nested/classify` | 7.725 ms | 7.403 ms | +4.3% | 3 runs | 7.177 ms → 7.403 ms → 8.817 ms |
| `classify/nested/contributors_inferred` | 314.2 µs | 628 µs | -50.0% | 3 runs | 525 µs → 643.4 µs → 628 µs |
| `classify/nested/grouped_report_filtered_by_confidence` | 247.2 µs | 276.9 µs | -10.7% | 3 runs | 276.3 µs → 291.6 µs → 276.9 µs |
| `classify/nested/grouped_report_filtered_by_ecosystem` | 254.2 µs | 294.7 µs | -13.7% | 3 runs | 281.7 µs → 294.7 µs → 303.7 µs |
| `classify/nested/grouped_report_filtered_by_kind` | 294.1 µs | 298.6 µs | -1.5% | 3 runs | 273.4 µs → 298.6 µs → 301.8 µs |
| `classify/nested/grouped_report_filtered_by_location` | 312.4 µs | 318.3 µs | -1.9% | 3 runs | 318.3 µs → 309.3 µs → 322.6 µs |
| `classify/nested/summary` | 29.71 ms | 28.08 ms | +5.8% | 3 runs | 25.9 ms → 28.08 ms → 29.42 ms |
| `classify/wide/child_tags` | 58.03 µs | 56.33 µs | +3.0% | 3 runs | 62.05 µs → 56.33 µs → 52.47 µs |
| `classify/wide/classify` | 263.7 µs | 211 µs | +25.0% | 3 runs | 266 µs → 211 µs → 194.6 µs |
| `darwin_scan/Bulk/1` | 30.56 ms | 27.96 ms | +9.3% | 3 runs | 27.21 ms → 27.96 ms → 33.24 ms |
| `darwin_scan/Bulk/8` | 31.39 ms | 20.27 ms | +54.8% | **Check slowdown** | 21.95 ms → 19.56 ms → 20.27 ms |
| `darwin_scan/Fstatat/1` | 33.26 ms | 37.28 ms | -10.8% | 3 runs | 27.15 ms → 42.08 ms → 37.28 ms |
| `darwin_scan/Fstatat/8` | 34.83 ms | 23.08 ms | +50.9% | **Check slowdown** | 25.58 ms → 23.08 ms → 16.58 ms |
| `engine/workers/1` | 16.43 ms | 15.29 ms | +7.4% | 3 runs | 9.785 ms → 15.29 ms → 35.4 ms |
| `engine/workers/16` | 15.05 ms | 14.96 ms | +0.6% | 3 runs | 30.14 ms → 12.58 ms → 14.96 ms |
| `engine/workers/4` | 26.46 ms | 14.17 ms | +86.7% | **Check slowdown** | 45.08 ms → 13.98 ms → 14.17 ms |
| `finalize/files_top50` | 6.511 ms | 4.74 ms | +37.3% | **Check slowdown** | 5.395 ms → 4.74 ms → 4.558 ms |
| `finalize/finish` | 3.541 ms | 2.714 ms | +30.5% | 3 runs | 3.047 ms → 2.679 ms → 2.714 ms |
| `finalize/finish_with_mounts` | 2.983 ms | 2.761 ms | +8.0% | 3 runs | 3.355 ms → 2.551 ms → 2.761 ms |
| `finalize/report_depth2_json` | 123.3 µs | 124.2 µs | -0.8% | 3 runs | 126.2 µs → 124.2 µs → 108.5 µs |
| `overlapping_roots/nested` | 6.523 ms | 5.865 ms | +11.2% | 3 runs | 5.548 ms → 5.865 ms → 6.082 ms |
| `overlapping_roots/single` | 7.544 ms | 5.504 ms | +37.1% | 3 runs | 6.019 ms → 5.504 ms → 4.522 ms |
| `plan/aliases/build` | 186.8 µs | 203.4 µs | -8.1% | 3 runs | 238.1 µs → 159.1 µs → 203.4 µs |
| `plan/competing/build` | 5.465 ms | 5.584 ms | -2.1% | 3 runs | 6.796 ms → 5.148 ms → 5.584 ms |
| `plan/hard_links/build` | 6.674 ms | 7.978 ms | -16.4% | 3 runs | 8.414 ms → 6.473 ms → 7.978 ms |
| `plan/hard_links/interrupt` | 4.475 ms | 4.243 ms | +5.5% | 3 runs | 4.243 ms → 3.21 ms → 4.265 ms |
| `plan/hard_links/json` | 102.5 µs | 110.6 µs | -7.4% | 3 runs | 133.2 µs → 104.3 µs → 110.6 µs |
| `plan/hard_links/report` | 1.982 ms | 2.106 ms | -5.9% | 3 runs | 2.106 ms → 1.735 ms → 2.158 ms |
| `plan/hard_links/select_all_clear` | 348.6 ns | 396 ns | -12.0% | 3 runs | 413.7 ns → 311.7 ns → 396 ns |
| `plan/hard_links/selection_totals` | 1.83 ms | 2.063 ms | -11.3% | 3 runs | 2.224 ms → 1.813 ms → 2.063 ms |
| `plan/hard_links/text` | 50.98 µs | 43.96 µs | +16.0% | 3 runs | 43.96 µs → 36.36 µs → 45.11 µs |
| `plan/home_diagnostics/build` | 2.517 ms | 3.119 ms | -19.3% | 3 runs | 3.119 ms → 3.222 ms → 2.515 ms |
| `plan/home_diagnostics/full_json` | 7.457 ms | 7.881 ms | -5.4% | 3 runs | 7.609 ms → 7.881 ms → 10.78 ms |
| `plan/home_diagnostics/full_report` | 4.938 ms | 3.477 ms | +42.0% | **Check slowdown** | 3.477 ms → 3.461 ms → 4.993 ms |
| `plan/home_diagnostics/limited_json` | 136.4 µs | 78.49 µs | +73.7% | **Check slowdown** | 78.49 µs → 64.81 µs → 97.82 µs |
| `plan/home_diagnostics/limited_report` | 59.21 µs | 40.07 µs | +47.8% | **Check slowdown** | 40.07 µs → 38.56 µs → 42.47 µs |
| `plan/home_diagnostics/limited_text` | 26.17 µs | 24.22 µs | +8.1% | 3 runs | 22.45 µs → 24.22 µs → 29.24 µs |
| `plan/nested_units/build` | 69.6 µs | 63.25 µs | +10.0% | 3 runs | 82.61 µs → 52.71 µs → 63.25 µs |
| `plan/no_candidates/build` | 6.39 µs | 6.791 µs | -5.9% | 3 runs | 8.364 µs → 6.791 µs → 6.424 µs |
| `plan/workspace/build` | 1.103 ms | 905.7 µs | +21.8% | 3 runs | 1.111 ms → 890.1 µs → 905.7 µs |
| `plan/workspace/interrupt` | 820 µs | 694.9 µs | +18.0% | 3 runs | 711.8 µs → 586.3 µs → 694.9 µs |
| `plan/workspace/json` | 1 ms | 1.079 ms | -7.3% | 3 runs | 1.195 ms → 912.1 µs → 1.079 ms |
| `plan/workspace/report` | 241.8 µs | 266.5 µs | -9.3% | 3 runs | 280.9 µs → 210.4 µs → 266.5 µs |
| `plan/workspace/select_all_clear` | 2.604 µs | 2.718 µs | -4.2% | 3 runs | 3.244 µs → 2.338 µs → 2.718 µs |
| `plan/workspace/selection_totals` | 2.569 µs | 3.105 µs | -17.3% | 3 runs | 3.342 µs → 2.285 µs → 3.105 µs |
| `plan/workspace/text` | 392 µs | 429.2 µs | -8.7% | 3 runs | 453.8 µs → 347.2 µs → 429.2 µs |
| `policy/100k/assess_artifacts` | 317.3 µs | 294.9 µs | +7.6% | 3 runs | 218.7 µs → 325.6 µs → 294.9 µs |
| `policy/100k/assess_point_x1000` | 1.041 ms | 796.5 µs | +30.7% | 3 runs | 691.9 µs → 1.168 ms → 796.5 µs |
| `policy/100k/assessor_new` | 90.85 µs | 74.7 µs | +21.6% | 3 runs | 64.68 µs → 74.7 µs → 79.12 µs |
| `policy/400k/assess_artifacts` | 793.1 µs | 775.7 µs | +2.2% | 3 runs | 600 µs → 963.5 µs → 775.7 µs |
| `policy/400k/assess_point_x1000` | 2.219 ms | 2.772 ms | -20.0% | 3 runs | 1.732 ms → 3.054 ms → 2.772 ms |
| `policy/400k/assessor_new` | 221.7 µs | 222.3 µs | -0.3% | 3 runs | 175.4 µs → 276.1 µs → 222.3 µs |
| `policy/800k/assess_artifacts` | 2.778 ms | 2.269 ms | +22.4% | **Check slowdown** | 2.157 ms → 2.849 ms → 2.269 ms |
| `policy/800k/assess_point_x1000` | 2.974 ms | 3.986 ms | -25.4% | 3 runs | 2.774 ms → 4.584 ms → 3.986 ms |
| `policy/800k/assessor_new` | 792.8 µs | 655.3 µs | +21.0% | 3 runs | 596 µs → 898.4 µs → 655.3 µs |
| `policy/alias_roots/assess_points_x1` | 5.039 µs | 4.334 µs | +16.3% | 3 runs | 4.403 µs → 4.255 µs → 4.334 µs |
| `policy/alias_roots/assessor_new` | 92.91 µs | 104.6 µs | -11.2% | 3 runs | 108.3 µs → 99.51 µs → 104.6 µs |
| `policy/boundaries/assess_points_x100` | 7.773 ms | 9.717 ms | -20.0% | 3 runs | 8.588 ms → 9.717 ms → 10.72 ms |
| `policy/boundaries/assessor_new` | 1.152 ms | 1.165 ms | -1.1% | 3 runs | 1.165 ms → 1.18 ms → 1.155 ms |
| `policy/collection_members/assess_points_x100` | 56.81 µs | 62.61 µs | -9.3% | 3 runs | 60.87 µs → 62.61 µs → 63.57 µs |
| `policy/collection_members/assessor_new` | 826.3 ns | 872.3 ns | -5.3% | 3 runs | 943.4 ns → 858.7 ns → 872.3 ns |
| `policy/deep_nesting/assess_points_x1` | 4.039 µs | 4.163 µs | -3.0% | 3 runs | 3.938 µs → 5.936 µs → 4.163 µs |
| `policy/deep_nesting/assessor_new` | 28.36 µs | 28.42 µs | -0.2% | 3 runs | 27 µs → 33.63 µs → 28.42 µs |
| `policy/interactive/browse_1000_x10` | 1.697 ms | 1.819 ms | -6.7% | 3 runs | 1.819 ms → 1.738 ms → 1.895 ms |
| `policy/many_labels/assess_points_x1` | 1.394 ms | 1.232 ms | +13.2% | 3 runs | 1.126 ms → 1.506 ms → 1.232 ms |
| `policy/many_labels/assessor_new` | 6.134 ms | 6.274 ms | -2.2% | 3 runs | 6.101 ms → 6.274 ms → 6.429 ms |
| `policy/multi_attach/assess_points_x1` | 15.45 µs | 18.19 µs | -15.0% | 3 runs | 18.19 µs → 17.59 µs → 18.28 µs |
| `policy/multi_attach/assessor_new` | 233 µs | 258.2 µs | -9.7% | 3 runs | 255.9 µs → 258.2 µs → 266.7 µs |
| `policy/nested_roots/assess_points_x1` | 3.999 µs | 4.249 µs | -5.9% | 3 runs | 3.928 µs → 5.312 µs → 4.249 µs |
| `policy/nested_roots/assessor_new` | 52.56 µs | 51.63 µs | +1.8% | 3 runs | 48.05 µs → 57.07 µs → 51.63 µs |
| `policy/nested_worktrees/assess_top` | 524.9 ns | 532.5 ns | -1.4% | 3 runs | 478.8 ns → 617.3 ns → 532.5 ns |
| `policy/nested_worktrees/assessor_new` | 18.37 ms | 17.86 ms | +2.8% | 3 runs | 16.58 ms → 22.94 ms → 17.86 ms |
| `policy/registry_build` | 6.451 µs | 6.31 µs | +2.2% | 3 runs | 6.082 µs → 6.31 µs → 8.148 µs |
| `render_depth2/json` | 94.99 µs | 100.1 µs | -5.1% | 3 runs | 106.7 µs → 100.1 µs → 92.67 µs |
| `render_depth2/text` | 119.2 µs | 131.6 µs | -9.4% | 3 runs | 131.6 µs → 109.5 µs → 177.4 µs |
| `tui/100k/cursor_move_and_frame_200x60` | 394.9 µs | 366.4 µs | +7.8% | 3 runs | 366.4 µs → 356.9 µs → 375.1 µs |
| `tui/100k/details_scroll_and_frame_200x60` | 382.1 µs | 387.5 µs | -1.4% | 3 runs | 371 µs → 387.5 µs → 395.2 µs |
| `tui/100k/enter_and_leave` | 721.7 ns | 782.7 ns | -7.8% | 3 runs | 844.7 ns → 781.7 ns → 782.7 ns |
| `tui/100k/global_search_name` | 1.23 ms | 1.361 ms | -9.6% | 3 runs | 1.361 ms → 1.266 ms → 1.423 ms |
| `tui/100k/global_search_path` | 2.761 ms | 3.027 ms | -8.8% | 3 runs | 3.266 ms → 3.027 ms → 2.979 ms |
| `tui/100k/largest_files_45mb` | 1.253 ms | 1.324 ms | -5.4% | 3 runs | 1.324 ms → 1.241 ms → 1.443 ms |
| `tui/100k/rescan/capture_and_reconcile_100k` | 27.21 ms | 30.81 ms | -11.7% | 3 runs | 29.84 ms → 35.09 ms → 30.81 ms |
| `tui/100k/rescan/capture_and_reconcile_10k` | 4.085 ms | 4.003 ms | +2.1% | 3 runs | 3.835 ms → 4.36 ms → 4.003 ms |
| `tui/100k/rescan/path_only_carry_100k` | 30.05 ms | 30.84 ms | -2.6% | 3 runs | 29.2 ms → 30.84 ms → 31.42 ms |
| `tui/100k/rescan/path_only_carry_10k` | 4.343 ms | 4.353 ms | -0.2% | 3 runs | 3.828 ms → 4.504 ms → 4.353 ms |
| `tui/100k/select_toggle_sync_totals` | 480 ns | 479.6 ns | +0.1% | 3 runs | 499.8 ns → 478.1 ns → 479.6 ns |
| `tui/100k/selection_local_unique_everything` | 3.527 ms | 3.618 ms | -2.5% | 3 runs | 3.584 ms → 3.618 ms → 3.688 ms |
| `tui/1m/cursor_move_and_frame_200x60` | 700 µs | 748.2 µs | -6.4% | 3 runs | 673.8 µs → 748.2 µs → 774.8 µs |
| `tui/1m/details_scroll_and_frame_200x60` | 940.8 µs | 656.1 µs | +43.4% | **Check slowdown** | 656.1 µs → 635.3 µs → 678.9 µs |
| `tui/1m/enter_and_leave` | 3.813 µs | 3.744 µs | +1.8% | 3 runs | 3.309 µs → 3.744 µs → 3.889 µs |
| `tui/1m/global_search_name` | 14.98 ms | 9.878 ms | +51.6% | **Check slowdown** | 9.61 ms → 9.878 ms → 13.4 ms |
| `tui/1m/global_search_path` | 41.76 ms | 30.46 ms | +37.1% | **Check slowdown** | 28.2 ms → 30.46 ms → 31.11 ms |
| `tui/1m/largest_files_45mb` | 21.51 ms | 15.31 ms | +40.5% | **Check slowdown** | 13.77 ms → 16.04 ms → 15.31 ms |
| `tui/1m/rescan/capture_and_reconcile_100k` | 65.17 ms | 45.75 ms | +42.5% | **Check slowdown** | 45.54 ms → 45.75 ms → 48.07 ms |
| `tui/1m/rescan/capture_and_reconcile_10k` | 14.62 ms | 8.765 ms | +66.8% | **Check slowdown** | 8.018 ms → 8.771 ms → 8.765 ms |
| `tui/1m/rescan/path_only_carry_100k` | 66.76 ms | 50.11 ms | +33.2% | **Check slowdown** | 47.84 ms → 50.11 ms → 51.41 ms |
| `tui/1m/rescan/path_only_carry_10k` | 13.67 ms | 8.905 ms | +53.5% | **Check slowdown** | 8.905 ms → 9.353 ms → 8.834 ms |
| `tui/1m/select_toggle_sync_totals` | 503.4 ns | 532.9 ns | -5.5% | 3 runs | 455.6 ns → 532.9 ns → 561.3 ns |
| `tui/1m/selection_local_unique_everything` | 71.04 ms | 57.07 ms | +24.5% | **Check slowdown** | 56.81 ms → 57.07 ms → 67.97 ms |
| `tui/500k/cursor_move_and_frame_200x60` | 730 µs | 696.1 µs | +4.9% | 3 runs | 664.1 µs → 696.1 µs → 786.3 µs |
| `tui/500k/details_scroll_and_frame_200x60` | 620.2 µs | 645.9 µs | -4.0% | 3 runs | 644.9 µs → 652.1 µs → 645.9 µs |
| `tui/500k/enter_and_leave` | 2.167 µs | 2.143 µs | +1.1% | 3 runs | 2.066 µs → 2.166 µs → 2.143 µs |
| `tui/500k/global_search_name` | 5.582 ms | 5.243 ms | +6.5% | 3 runs | 5.087 ms → 5.243 ms → 5.862 ms |
| `tui/500k/global_search_path` | 14.18 ms | 14.82 ms | -4.3% | 3 runs | 14.18 ms → 15.26 ms → 14.82 ms |
| `tui/500k/largest_files_45mb` | 6.998 ms | 7.139 ms | -2.0% | 3 runs | 6.781 ms → 7.376 ms → 7.139 ms |
| `tui/500k/rescan/capture_and_reconcile_100k` | 34.46 ms | 36.01 ms | -4.3% | 3 runs | 35.31 ms → 50.24 ms → 36.01 ms |
| `tui/500k/rescan/capture_and_reconcile_10k` | 6.817 ms | 6.576 ms | +3.7% | 3 runs | 6.429 ms → 8.222 ms → 6.576 ms |
| `tui/500k/rescan/path_only_carry_100k` | 37.76 ms | 39.38 ms | -4.1% | 3 runs | 35.46 ms → 39.38 ms → 43.15 ms |
| `tui/500k/rescan/path_only_carry_10k` | 7.854 ms | 7.562 ms | +3.9% | 3 runs | 6.809 ms → 8.913 ms → 7.562 ms |
| `tui/500k/select_toggle_sync_totals` | 459.7 ns | 506.3 ns | -9.2% | 3 runs | 506.3 ns → 499.5 ns → 515.9 ns |
| `tui/500k/selection_local_unique_everything` | 25.64 ms | 26.71 ms | -4.0% | 3 runs | 25.74 ms → 27.28 ms → 26.71 ms |
| `tui/review/add_matching_input` | 22.62 µs | 22.4 µs | +1.0% | 3 runs | 20.67 µs → 22.4 µs → 28.99 µs |
| `tui/review/cached_return` | 104.2 ns | 107 ns | -2.6% | 3 runs | 105.1 ns → 107 ns → 131.8 ns |
| `tui/review/cursor_and_frame` | 474.6 µs | 535 µs | -11.3% | 3 runs | 465.3 µs → 535 µs → 585.2 µs |
| `tui/review/diagnostic_page_keys` | 116.8 ns | 119.6 ns | -2.4% | 3 runs | 117.7 ns → 119.6 ns → 168.3 ns |
| `tui/review/filter_diagnostics` | 79.15 µs | 85.06 µs | -6.9% | 3 runs | 81.37 µs → 85.06 µs → 112.1 µs |
| `tui/review/hard_link_accounting` | 3.671 ms | 4.014 ms | -8.5% | 3 runs | 3.609 ms → 4.014 ms → 5.982 ms |
| `tui/review/list_failure_and_recovery` | 13.65 µs | 14.81 µs | -7.8% | 3 runs | 14.81 µs → 14.09 µs → 20.51 µs |
| `tui/review/open_existing_scan_end_to_end` | 13.25 ms | 13.21 ms | +0.3% | 3 runs | 13.04 ms → 13.21 ms → 18.3 ms |
| `tui/review/planner_only` | 16.95 ms | 13.65 ms | +24.2% | 3 runs | 13.32 ms → 13.65 ms → 16.3 ms |
| `tui/review/prepare_and_publish` | 14.17 ms | 15.93 ms | -11.1% | 3 runs | 13.23 ms → 15.93 ms → 18.56 ms |
| `tui/review/rescan_invalidation` | 3.535 µs | 3.536 µs | -0.0% | 3 runs | 3.536 µs → 3.535 µs → 4.371 µs |
| `tui/review/resize_open_details` | 24.9 µs | 25.94 µs | -4.0% | 3 runs | 25.48 µs → 25.94 µs → 32.91 µs |
| `tui/review/same_list_refresh` | 13.36 µs | 13.4 µs | -0.3% | 3 runs | 13.36 µs → 13.4 µs → 19.09 µs |
| `tui/review/toggle_input` | 189.2 ns | 202.3 ns | -6.5% | 3 runs | 185.5 ns → 202.3 ns → 279.3 ns |
| `tui/wide100k/cursor_move_and_frame_200x60` | 1.043 ms | 692.3 µs | +50.6% | **Check slowdown** | 692.3 µs → 688.5 µs → 856.1 µs |
| `tui/wide100k/listing_entries_allocated` | 1.375 ms | 1.185 ms | +16.0% | **Check slowdown** | 1.185 ms → 1.347 ms → 1.168 ms |
| `tui/wide100k/listing_entries_unique` | 1.311 ms | 1.218 ms | +7.7% | 3 runs | 1.163 ms → 1.218 ms → 1.315 ms |
| `tui/wide100k/listing_kind_allocated` | 7.999 ms | 7.256 ms | +10.2% | 3 runs | 7.237 ms → 7.256 ms → 8.311 ms |
| `tui/wide100k/listing_kind_unique` | 7.934 ms | 7.421 ms | +6.9% | 3 runs | 7.421 ms → 7.195 ms → 7.499 ms |
| `tui/wide100k/listing_modified_allocated` | 4.495 ms | 3.427 ms | +31.2% | **Check slowdown** | 3.094 ms → 3.427 ms → 4.094 ms |
| `tui/wide100k/listing_modified_unique` | 3.457 ms | 3.197 ms | +8.1% | 3 runs | 3.094 ms → 3.197 ms → 3.221 ms |
| `tui/wide100k/listing_name_allocated` | 1.348 ms | 1.209 ms | +11.5% | 3 runs | 1.205 ms → 1.209 ms → 1.269 ms |
| `tui/wide100k/listing_name_unique` | 1.581 ms | 1.205 ms | +31.2% | **Check slowdown** | 1.192 ms → 1.205 ms → 1.265 ms |
| `tui/wide100k/listing_size_allocated` | 3.569 ms | 3.059 ms | +16.7% | **Check slowdown** | 3.037 ms → 3.059 ms → 3.561 ms |
| `tui/wide100k/listing_size_unique` | 4.227 ms | 3.055 ms | +38.4% | **Check slowdown** | 3.055 ms → 3.046 ms → 3.628 ms |
| `tui/wide100k/local_filter_keystroke` | 6.789 ms | 5.959 ms | +13.9% | 3 runs | 5.959 ms → 5.801 ms → 7.208 ms |
| `tui/wide100k/open_dir` | 3.446 ms | 3.14 ms | +9.7% | 3 runs | 3.14 ms → 3.018 ms → 3.892 ms |
