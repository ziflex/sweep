## Sweep performance · macOS 15 arm64

`3aa2279323ea` · 2026-12-27T00:28:49+00:00 · Apple M1 (Virtual) (3 CPUs) · rustc 1.100.1 (20ddd0171 2026-11-25)

175 measured, 175 compared, **28 possible slowdowns**. Build and discovery took 216.62 s, measurements took 272.78 s.

Recent matching main runs (oldest first) — `0a3e307b5f49` (2026-12-24), `939d0f93e192` (2026-12-25)

### Review these changes

- classify/locations/wildcard_var_folders +26.1% (3.027 ms → 3.817 ms)
- classify/nested/classify +20.9% (7.29 ms → 8.817 ms)
- engine/workers/1 +182.4% (12.54 ms → 35.4 ms)
- plan/home_diagnostics/full_json +39.2% (7.745 ms → 10.78 ms)
- plan/home_diagnostics/full_report +43.9% (3.469 ms → 4.993 ms)
- plan/home_diagnostics/limited_json +36.5% (71.65 µs → 97.82 µs)
- plan/home_diagnostics/limited_text +25.3% (23.34 µs → 29.24 µs)
- render_depth2/text +47.2% (120.5 µs → 177.4 µs)
- tui/1m/global_search_name +37.6% (9.744 ms → 13.4 ms)
- tui/1m/selection_local_unique_everything +19.4% (56.94 ms → 67.97 ms)
- tui/500k/cursor_move_and_frame_200x60 +15.6% (680.1 µs → 786.3 µs)
- tui/review/cached_return +24.3% (106 ns → 131.8 ns)
- tui/review/diagnostic_page_keys +41.9% (118.7 ns → 168.3 ns)
- tui/review/filter_diagnostics +34.7% (83.22 µs → 112.1 µs)
- tui/review/hard_link_accounting +57.0% (3.811 ms → 5.982 ms)
- tui/review/list_failure_and_recovery +41.9% (14.45 µs → 20.51 µs)
- tui/review/open_existing_scan_end_to_end +39.5% (13.12 ms → 18.3 ms)
- tui/review/planner_only +20.9% (13.49 ms → 16.3 ms)
- tui/review/rescan_invalidation +23.6% (3.535 µs → 4.371 µs)
- tui/review/resize_open_details +28.0% (25.71 µs → 32.91 µs)
- tui/review/same_list_refresh +42.7% (13.38 µs → 19.09 µs)
- tui/review/toggle_input +44.1% (193.9 ns → 279.3 ns)
- tui/wide100k/cursor_move_and_frame_200x60 +24.0% (690.4 µs → 856.1 µs)
- tui/wide100k/listing_modified_allocated +25.6% (3.261 ms → 4.094 ms)
- tui/wide100k/listing_size_allocated +16.8% (3.048 ms → 3.561 ms)
- tui/wide100k/listing_size_unique +18.9% (3.05 ms → 3.628 ms)
- tui/wide100k/local_filter_keystroke +22.6% (5.88 ms → 7.208 ms)
- tui/wide100k/open_dir +26.4% (3.079 ms → 3.892 ms)

Lower is faster. Review increases of at least 15% that clear the uncertainty and historical variability checks. Timing is advisory.

| Benchmark | Median | Reference | Change | Evidence | Prior medians, oldest first |
|---|---:|---:|---:|---|---|
| `classify/100k/analysis` | 13.69 ms | 12.76 ms | +7.2% | 2 runs | 13.73 ms → 11.79 ms |
| `classify/100k/cancel_before_start` | 21.27 µs | 21.04 µs | +1.1% | 2 runs | 24.02 µs → 18.05 µs |
| `classify/100k/classify` | 4.364 ms | 4.216 ms | +3.5% | 2 runs | 4.817 ms → 3.615 ms |
| `classify/100k/contributors_inferred` | 11.06 µs | 10.61 µs | +4.3% | 2 runs | 11.68 µs → 9.534 µs |
| `classify/100k/effective_lookup_x1000` | 84.08 µs | 93.89 µs | -10.4% | 2 runs | 111.3 µs → 76.52 µs |
| `classify/100k/grouped_report` | 3.259 µs | 3.544 µs | -8.1% | 2 runs | 3.582 µs → 3.506 µs |
| `classify/100k/grouped_report_filtered` | 4.419 µs | 4.46 µs | -0.9% | 2 runs | 4.696 µs → 4.224 µs |
| `classify/100k/summary` | 3.934 ms | 4.238 ms | -7.2% | 2 runs | 4.185 ms → 4.292 ms |
| `classify/400k/analysis` | 49.31 ms | 43.33 ms | +13.8% | 2 runs | 46.74 ms → 39.92 ms |
| `classify/400k/cancel_before_start` | 24.2 µs | 26.31 µs | -8.0% | 2 runs | 25.39 µs → 27.24 µs |
| `classify/400k/classify` | 12.85 ms | 11.76 ms | +9.2% | 2 runs | 13.1 ms → 10.42 ms |
| `classify/400k/contributors_inferred` | 66.6 µs | 46.31 µs | +43.8% | 2 runs | 47.64 µs → 44.98 µs |
| `classify/400k/effective_lookup_x1000` | 149.1 µs | 155.3 µs | -4.0% | 2 runs | 163.6 µs → 147 µs |
| `classify/400k/grouped_report` | 8.918 µs | 8.483 µs | +5.1% | 2 runs | 9.177 µs → 7.788 µs |
| `classify/400k/grouped_report_filtered` | 10.99 µs | 11.72 µs | -6.2% | 2 runs | 13.17 µs → 10.27 µs |
| `classify/400k/summary` | 16.77 ms | 18.31 ms | -8.4% | 2 runs | 21.45 ms → 15.18 ms |
| `classify/800k/analysis` | 122.7 ms | 108.4 ms | +13.2% | 2 runs | 124.2 ms → 92.58 ms |
| `classify/800k/cancel_before_start` | 20.02 µs | 27.05 µs | -26.0% | 2 runs | 30.34 µs → 23.76 µs |
| `classify/800k/classify` | 33.57 ms | 32.27 ms | +4.0% | 2 runs | 33.85 ms → 30.69 ms |
| `classify/800k/contributors_inferred` | 148.6 µs | 139 µs | +6.9% | 2 runs | 143.3 µs → 134.7 µs |
| `classify/800k/effective_lookup_x1000` | 165.5 µs | 170.7 µs | -3.0% | 2 runs | 191.7 µs → 149.6 µs |
| `classify/800k/grouped_report` | 28.83 µs | 27.97 µs | +3.1% | 2 runs | 31.12 µs → 24.82 µs |
| `classify/800k/grouped_report_filtered` | 40.89 µs | 38.05 µs | +7.5% | 2 runs | 38.36 µs → 37.75 µs |
| `classify/800k/summary` | 53.35 ms | 42.55 ms | +25.4% | 2 runs | 46.87 ms → 38.23 ms |
| `classify/explorer/artifacts_regroup` | 27.02 µs | 30.76 µs | -12.2% | 2 runs | 31.5 µs → 30.02 µs |
| `classify/explorer/artifacts_unclassified_toggle` | 14.31 µs | 16.12 µs | -11.2% | 2 runs | 16.52 µs → 15.71 µs |
| `classify/explorer/artifacts_view_frame_200x60` | 232.2 µs | 279.8 µs | -17.0% | 2 runs | 270 µs → 289.7 µs |
| `classify/explorer/explorer_frame_with_labels_200x60` | 319.7 µs | 312.9 µs | +2.2% | 2 runs | 311.7 µs → 314.1 µs |
| `classify/explorer/listing_ecosystem_filter` | 1.056 ms | 986.7 µs | +7.1% | 2 runs | 957.2 µs → 1.016 ms |
| `classify/explorer/listing_no_label_filter` | 128.4 µs | 119.2 µs | +7.7% | 2 runs | 121.4 µs → 117.1 µs |
| `classify/explorer/listing_unclassified_filter` | 946.2 µs | 952.4 µs | -0.7% | 2 runs | 888.7 µs → 1.016 ms |
| `classify/locations/broad_home` | 695.2 µs | 623.8 µs | +11.4% | 2 runs | 577 µs → 670.6 µs |
| `classify/locations/narrow_dir_root` | 48.28 µs | 44.21 µs | +9.2% | 2 runs | 38.88 µs → 49.53 µs |
| `classify/locations/narrow_file_root` | 43.64 µs | 45.53 µs | -4.1% | 2 runs | 40.12 µs → 50.94 µs |
| `classify/locations/overlapping_roots` | 2.3 ms | 2.032 ms | +13.2% | 2 runs | 1.906 ms → 2.159 ms |
| `classify/locations/wildcard_var_folders` | 3.817 ms | 3.027 ms | +26.1% | **Check slowdown** | 2.88 ms → 3.173 ms |
| `classify/nested/analysis` | 53.42 ms | 53.32 ms | +0.2% | 2 runs | 55.65 ms → 50.99 ms |
| `classify/nested/classify` | 8.817 ms | 7.29 ms | +20.9% | **Check slowdown** | 7.177 ms → 7.403 ms |
| `classify/nested/contributors_inferred` | 628 µs | 584.2 µs | +7.5% | 2 runs | 525 µs → 643.4 µs |
| `classify/nested/grouped_report_filtered_by_confidence` | 276.9 µs | 284 µs | -2.5% | 2 runs | 276.3 µs → 291.6 µs |
| `classify/nested/grouped_report_filtered_by_ecosystem` | 303.7 µs | 288.2 µs | +5.4% | 2 runs | 281.7 µs → 294.7 µs |
| `classify/nested/grouped_report_filtered_by_kind` | 301.8 µs | 286 µs | +5.5% | 2 runs | 273.4 µs → 298.6 µs |
| `classify/nested/grouped_report_filtered_by_location` | 322.6 µs | 313.8 µs | +2.8% | 2 runs | 318.3 µs → 309.3 µs |
| `classify/nested/summary` | 29.42 ms | 26.99 ms | +9.0% | 2 runs | 25.9 ms → 28.08 ms |
| `classify/wide/child_tags` | 52.47 µs | 59.19 µs | -11.4% | 2 runs | 62.05 µs → 56.33 µs |
| `classify/wide/classify` | 194.6 µs | 238.5 µs | -18.4% | 2 runs | 266 µs → 211 µs |
| `darwin_scan/Bulk/1` | 33.24 ms | 27.58 ms | +20.5% | 2 runs | 27.21 ms → 27.96 ms |
| `darwin_scan/Bulk/8` | 20.27 ms | 20.75 ms | -2.3% | 2 runs | 21.95 ms → 19.56 ms |
| `darwin_scan/Fstatat/1` | 37.28 ms | 34.62 ms | +7.7% | 2 runs | 27.15 ms → 42.08 ms |
| `darwin_scan/Fstatat/8` | 16.58 ms | 24.33 ms | -31.8% | 2 runs | 25.58 ms → 23.08 ms |
| `engine/workers/1` | 35.4 ms | 12.54 ms | +182.4% | **Check slowdown** | 9.785 ms → 15.29 ms |
| `engine/workers/16` | 14.96 ms | 21.36 ms | -30.0% | 2 runs | 30.14 ms → 12.58 ms |
| `engine/workers/4` | 14.17 ms | 29.53 ms | -52.0% | 2 runs | 45.08 ms → 13.98 ms |
| `finalize/files_top50` | 4.558 ms | 5.068 ms | -10.1% | 2 runs | 5.395 ms → 4.74 ms |
| `finalize/finish` | 2.714 ms | 2.863 ms | -5.2% | 2 runs | 3.047 ms → 2.679 ms |
| `finalize/finish_with_mounts` | 2.761 ms | 2.953 ms | -6.5% | 2 runs | 3.355 ms → 2.551 ms |
| `finalize/report_depth2_json` | 108.5 µs | 125.2 µs | -13.4% | 2 runs | 126.2 µs → 124.2 µs |
| `overlapping_roots/nested` | 6.082 ms | 5.706 ms | +6.6% | 2 runs | 5.548 ms → 5.865 ms |
| `overlapping_roots/single` | 4.522 ms | 5.761 ms | -21.5% | 2 runs | 6.019 ms → 5.504 ms |
| `plan/aliases/build` | 203.4 µs | 198.6 µs | +2.4% | 2 runs | 238.1 µs → 159.1 µs |
| `plan/competing/build` | 5.584 ms | 5.972 ms | -6.5% | 2 runs | 6.796 ms → 5.148 ms |
| `plan/hard_links/build` | 7.978 ms | 7.443 ms | +7.2% | 2 runs | 8.414 ms → 6.473 ms |
| `plan/hard_links/interrupt` | 4.265 ms | 3.726 ms | +14.4% | 2 runs | 4.243 ms → 3.21 ms |
| `plan/hard_links/json` | 110.6 µs | 118.7 µs | -6.9% | 2 runs | 133.2 µs → 104.3 µs |
| `plan/hard_links/report` | 2.158 ms | 1.921 ms | +12.3% | 2 runs | 2.106 ms → 1.735 ms |
| `plan/hard_links/select_all_clear` | 396 ns | 362.7 ns | +9.2% | 2 runs | 413.7 ns → 311.7 ns |
| `plan/hard_links/selection_totals` | 2.063 ms | 2.018 ms | +2.2% | 2 runs | 2.224 ms → 1.813 ms |
| `plan/hard_links/text` | 45.11 µs | 40.16 µs | +12.3% | 2 runs | 43.96 µs → 36.36 µs |
| `plan/home_diagnostics/build` | 2.515 ms | 3.171 ms | -20.7% | 2 runs | 3.119 ms → 3.222 ms |
| `plan/home_diagnostics/full_json` | 10.78 ms | 7.745 ms | +39.2% | **Check slowdown** | 7.609 ms → 7.881 ms |
| `plan/home_diagnostics/full_report` | 4.993 ms | 3.469 ms | +43.9% | **Check slowdown** | 3.477 ms → 3.461 ms |
| `plan/home_diagnostics/limited_json` | 97.82 µs | 71.65 µs | +36.5% | **Check slowdown** | 78.49 µs → 64.81 µs |
| `plan/home_diagnostics/limited_report` | 42.47 µs | 39.31 µs | +8.0% | 2 runs | 40.07 µs → 38.56 µs |
| `plan/home_diagnostics/limited_text` | 29.24 µs | 23.34 µs | +25.3% | **Check slowdown** | 22.45 µs → 24.22 µs |
| `plan/nested_units/build` | 63.25 µs | 67.66 µs | -6.5% | 2 runs | 82.61 µs → 52.71 µs |
| `plan/no_candidates/build` | 6.424 µs | 7.578 µs | -15.2% | 2 runs | 8.364 µs → 6.791 µs |
| `plan/workspace/build` | 905.7 µs | 1.001 ms | -9.5% | 2 runs | 1.111 ms → 890.1 µs |
| `plan/workspace/interrupt` | 694.9 µs | 649.1 µs | +7.1% | 2 runs | 711.8 µs → 586.3 µs |
| `plan/workspace/json` | 1.079 ms | 1.053 ms | +2.4% | 2 runs | 1.195 ms → 912.1 µs |
| `plan/workspace/report` | 266.5 µs | 245.6 µs | +8.5% | 2 runs | 280.9 µs → 210.4 µs |
| `plan/workspace/select_all_clear` | 2.718 µs | 2.791 µs | -2.6% | 2 runs | 3.244 µs → 2.338 µs |
| `plan/workspace/selection_totals` | 3.105 µs | 2.813 µs | +10.4% | 2 runs | 3.342 µs → 2.285 µs |
| `plan/workspace/text` | 429.2 µs | 400.5 µs | +7.1% | 2 runs | 453.8 µs → 347.2 µs |
| `policy/100k/assess_artifacts` | 294.9 µs | 272.2 µs | +8.4% | 2 runs | 218.7 µs → 325.6 µs |
| `policy/100k/assess_point_x1000` | 796.5 µs | 930 µs | -14.4% | 2 runs | 691.9 µs → 1.168 ms |
| `policy/100k/assessor_new` | 79.12 µs | 69.69 µs | +13.5% | 2 runs | 64.68 µs → 74.7 µs |
| `policy/400k/assess_artifacts` | 775.7 µs | 781.8 µs | -0.8% | 2 runs | 600 µs → 963.5 µs |
| `policy/400k/assess_point_x1000` | 2.772 ms | 2.393 ms | +15.8% | 2 runs | 1.732 ms → 3.054 ms |
| `policy/400k/assessor_new` | 222.3 µs | 225.8 µs | -1.5% | 2 runs | 175.4 µs → 276.1 µs |
| `policy/800k/assess_artifacts` | 2.269 ms | 2.503 ms | -9.3% | 2 runs | 2.157 ms → 2.849 ms |
| `policy/800k/assess_point_x1000` | 3.986 ms | 3.679 ms | +8.3% | 2 runs | 2.774 ms → 4.584 ms |
| `policy/800k/assessor_new` | 655.3 µs | 747.2 µs | -12.3% | 2 runs | 596 µs → 898.4 µs |
| `policy/alias_roots/assess_points_x1` | 4.334 µs | 4.329 µs | +0.1% | 2 runs | 4.403 µs → 4.255 µs |
| `policy/alias_roots/assessor_new` | 104.6 µs | 103.9 µs | +0.7% | 2 runs | 108.3 µs → 99.51 µs |
| `policy/boundaries/assess_points_x100` | 10.72 ms | 9.152 ms | +17.1% | 2 runs | 8.588 ms → 9.717 ms |
| `policy/boundaries/assessor_new` | 1.155 ms | 1.173 ms | -1.5% | 2 runs | 1.165 ms → 1.18 ms |
| `policy/collection_members/assess_points_x100` | 63.57 µs | 61.74 µs | +3.0% | 2 runs | 60.87 µs → 62.61 µs |
| `policy/collection_members/assessor_new` | 872.3 ns | 901.1 ns | -3.2% | 2 runs | 943.4 ns → 858.7 ns |
| `policy/deep_nesting/assess_points_x1` | 4.163 µs | 4.937 µs | -15.7% | 2 runs | 3.938 µs → 5.936 µs |
| `policy/deep_nesting/assessor_new` | 28.42 µs | 30.31 µs | -6.2% | 2 runs | 27 µs → 33.63 µs |
| `policy/interactive/browse_1000_x10` | 1.895 ms | 1.779 ms | +6.5% | 2 runs | 1.819 ms → 1.738 ms |
| `policy/many_labels/assess_points_x1` | 1.232 ms | 1.316 ms | -6.4% | 2 runs | 1.126 ms → 1.506 ms |
| `policy/many_labels/assessor_new` | 6.429 ms | 6.188 ms | +3.9% | 2 runs | 6.101 ms → 6.274 ms |
| `policy/multi_attach/assess_points_x1` | 18.28 µs | 17.89 µs | +2.2% | 2 runs | 18.19 µs → 17.59 µs |
| `policy/multi_attach/assessor_new` | 266.7 µs | 257.1 µs | +3.7% | 2 runs | 255.9 µs → 258.2 µs |
| `policy/nested_roots/assess_points_x1` | 4.249 µs | 4.62 µs | -8.0% | 2 runs | 3.928 µs → 5.312 µs |
| `policy/nested_roots/assessor_new` | 51.63 µs | 52.56 µs | -1.8% | 2 runs | 48.05 µs → 57.07 µs |
| `policy/nested_worktrees/assess_top` | 532.5 ns | 548.1 ns | -2.8% | 2 runs | 478.8 ns → 617.3 ns |
| `policy/nested_worktrees/assessor_new` | 17.86 ms | 19.76 ms | -9.6% | 2 runs | 16.58 ms → 22.94 ms |
| `policy/registry_build` | 8.148 µs | 6.196 µs | +31.5% | 2 runs | 6.082 µs → 6.31 µs |
| `render_depth2/json` | 92.67 µs | 103.4 µs | -10.4% | 2 runs | 106.7 µs → 100.1 µs |
| `render_depth2/text` | 177.4 µs | 120.5 µs | +47.2% | **Check slowdown** | 131.6 µs → 109.5 µs |
| `tui/100k/cursor_move_and_frame_200x60` | 375.1 µs | 361.7 µs | +3.7% | 2 runs | 366.4 µs → 356.9 µs |
| `tui/100k/details_scroll_and_frame_200x60` | 395.2 µs | 379.3 µs | +4.2% | 2 runs | 371 µs → 387.5 µs |
| `tui/100k/enter_and_leave` | 782.7 ns | 813.2 ns | -3.8% | 2 runs | 844.7 ns → 781.7 ns |
| `tui/100k/global_search_name` | 1.423 ms | 1.314 ms | +8.4% | 2 runs | 1.361 ms → 1.266 ms |
| `tui/100k/global_search_path` | 2.979 ms | 3.147 ms | -5.3% | 2 runs | 3.266 ms → 3.027 ms |
| `tui/100k/largest_files_45mb` | 1.443 ms | 1.283 ms | +12.5% | 2 runs | 1.324 ms → 1.241 ms |
| `tui/100k/rescan/capture_and_reconcile_100k` | 30.81 ms | 32.47 ms | -5.1% | 2 runs | 29.84 ms → 35.09 ms |
| `tui/100k/rescan/capture_and_reconcile_10k` | 4.003 ms | 4.098 ms | -2.3% | 2 runs | 3.835 ms → 4.36 ms |
| `tui/100k/rescan/path_only_carry_100k` | 31.42 ms | 30.02 ms | +4.7% | 2 runs | 29.2 ms → 30.84 ms |
| `tui/100k/rescan/path_only_carry_10k` | 4.353 ms | 4.166 ms | +4.5% | 2 runs | 3.828 ms → 4.504 ms |
| `tui/100k/select_toggle_sync_totals` | 479.6 ns | 488.9 ns | -1.9% | 2 runs | 499.8 ns → 478.1 ns |
| `tui/100k/selection_local_unique_everything` | 3.688 ms | 3.601 ms | +2.4% | 2 runs | 3.584 ms → 3.618 ms |
| `tui/1m/cursor_move_and_frame_200x60` | 774.8 µs | 711 µs | +9.0% | 2 runs | 673.8 µs → 748.2 µs |
| `tui/1m/details_scroll_and_frame_200x60` | 678.9 µs | 645.7 µs | +5.1% | 2 runs | 656.1 µs → 635.3 µs |
| `tui/1m/enter_and_leave` | 3.889 µs | 3.526 µs | +10.3% | 2 runs | 3.309 µs → 3.744 µs |
| `tui/1m/global_search_name` | 13.4 ms | 9.744 ms | +37.6% | **Check slowdown** | 9.61 ms → 9.878 ms |
| `tui/1m/global_search_path` | 31.11 ms | 29.33 ms | +6.1% | 2 runs | 28.2 ms → 30.46 ms |
| `tui/1m/largest_files_45mb` | 15.31 ms | 14.9 ms | +2.7% | 2 runs | 13.77 ms → 16.04 ms |
| `tui/1m/rescan/capture_and_reconcile_100k` | 48.07 ms | 45.64 ms | +5.3% | 2 runs | 45.54 ms → 45.75 ms |
| `tui/1m/rescan/capture_and_reconcile_10k` | 8.765 ms | 8.395 ms | +4.4% | 2 runs | 8.018 ms → 8.771 ms |
| `tui/1m/rescan/path_only_carry_100k` | 51.41 ms | 48.98 ms | +5.0% | 2 runs | 47.84 ms → 50.11 ms |
| `tui/1m/rescan/path_only_carry_10k` | 8.834 ms | 9.129 ms | -3.2% | 2 runs | 8.905 ms → 9.353 ms |
| `tui/1m/select_toggle_sync_totals` | 561.3 ns | 494.2 ns | +13.6% | 2 runs | 455.6 ns → 532.9 ns |
| `tui/1m/selection_local_unique_everything` | 67.97 ms | 56.94 ms | +19.4% | **Check slowdown** | 56.81 ms → 57.07 ms |
| `tui/500k/cursor_move_and_frame_200x60` | 786.3 µs | 680.1 µs | +15.6% | **Check slowdown** | 664.1 µs → 696.1 µs |
| `tui/500k/details_scroll_and_frame_200x60` | 645.9 µs | 648.5 µs | -0.4% | 2 runs | 644.9 µs → 652.1 µs |
| `tui/500k/enter_and_leave` | 2.143 µs | 2.116 µs | +1.3% | 2 runs | 2.066 µs → 2.166 µs |
| `tui/500k/global_search_name` | 5.862 ms | 5.165 ms | +13.5% | 2 runs | 5.087 ms → 5.243 ms |
| `tui/500k/global_search_path` | 14.82 ms | 14.72 ms | +0.6% | 2 runs | 14.18 ms → 15.26 ms |
| `tui/500k/largest_files_45mb` | 7.139 ms | 7.079 ms | +0.9% | 2 runs | 6.781 ms → 7.376 ms |
| `tui/500k/rescan/capture_and_reconcile_100k` | 36.01 ms | 42.77 ms | -15.8% | 2 runs | 35.31 ms → 50.24 ms |
| `tui/500k/rescan/capture_and_reconcile_10k` | 6.576 ms | 7.325 ms | -10.2% | 2 runs | 6.429 ms → 8.222 ms |
| `tui/500k/rescan/path_only_carry_100k` | 43.15 ms | 37.42 ms | +15.3% | 2 runs | 35.46 ms → 39.38 ms |
| `tui/500k/rescan/path_only_carry_10k` | 7.562 ms | 7.861 ms | -3.8% | 2 runs | 6.809 ms → 8.913 ms |
| `tui/500k/select_toggle_sync_totals` | 515.9 ns | 502.9 ns | +2.6% | 2 runs | 506.3 ns → 499.5 ns |
| `tui/500k/selection_local_unique_everything` | 26.71 ms | 26.51 ms | +0.8% | 2 runs | 25.74 ms → 27.28 ms |
| `tui/review/add_matching_input` | 28.99 µs | 21.53 µs | +34.6% | 2 runs | 20.67 µs → 22.4 µs |
| `tui/review/cached_return` | 131.8 ns | 106 ns | +24.3% | **Check slowdown** | 105.1 ns → 107 ns |
| `tui/review/cursor_and_frame` | 585.2 µs | 500.2 µs | +17.0% | 2 runs | 465.3 µs → 535 µs |
| `tui/review/diagnostic_page_keys` | 168.3 ns | 118.7 ns | +41.9% | **Check slowdown** | 117.7 ns → 119.6 ns |
| `tui/review/filter_diagnostics` | 112.1 µs | 83.22 µs | +34.7% | **Check slowdown** | 81.37 µs → 85.06 µs |
| `tui/review/hard_link_accounting` | 5.982 ms | 3.811 ms | +57.0% | **Check slowdown** | 3.609 ms → 4.014 ms |
| `tui/review/list_failure_and_recovery` | 20.51 µs | 14.45 µs | +41.9% | **Check slowdown** | 14.81 µs → 14.09 µs |
| `tui/review/open_existing_scan_end_to_end` | 18.3 ms | 13.12 ms | +39.5% | **Check slowdown** | 13.04 ms → 13.21 ms |
| `tui/review/planner_only` | 16.3 ms | 13.49 ms | +20.9% | **Check slowdown** | 13.32 ms → 13.65 ms |
| `tui/review/prepare_and_publish` | 18.56 ms | 14.58 ms | +27.3% | 2 runs | 13.23 ms → 15.93 ms |
| `tui/review/rescan_invalidation` | 4.371 µs | 3.535 µs | +23.6% | **Check slowdown** | 3.536 µs → 3.535 µs |
| `tui/review/resize_open_details` | 32.91 µs | 25.71 µs | +28.0% | **Check slowdown** | 25.48 µs → 25.94 µs |
| `tui/review/same_list_refresh` | 19.09 µs | 13.38 µs | +42.7% | **Check slowdown** | 13.36 µs → 13.4 µs |
| `tui/review/toggle_input` | 279.3 ns | 193.9 ns | +44.1% | **Check slowdown** | 185.5 ns → 202.3 ns |
| `tui/wide100k/cursor_move_and_frame_200x60` | 856.1 µs | 690.4 µs | +24.0% | **Check slowdown** | 692.3 µs → 688.5 µs |
| `tui/wide100k/listing_entries_allocated` | 1.168 ms | 1.266 ms | -7.7% | 2 runs | 1.185 ms → 1.347 ms |
| `tui/wide100k/listing_entries_unique` | 1.315 ms | 1.19 ms | +10.5% | 2 runs | 1.163 ms → 1.218 ms |
| `tui/wide100k/listing_kind_allocated` | 8.311 ms | 7.246 ms | +14.7% | 2 runs | 7.237 ms → 7.256 ms |
| `tui/wide100k/listing_kind_unique` | 7.499 ms | 7.308 ms | +2.6% | 2 runs | 7.421 ms → 7.195 ms |
| `tui/wide100k/listing_modified_allocated` | 4.094 ms | 3.261 ms | +25.6% | **Check slowdown** | 3.094 ms → 3.427 ms |
| `tui/wide100k/listing_modified_unique` | 3.221 ms | 3.146 ms | +2.4% | 2 runs | 3.094 ms → 3.197 ms |
| `tui/wide100k/listing_name_allocated` | 1.269 ms | 1.207 ms | +5.2% | 2 runs | 1.205 ms → 1.209 ms |
| `tui/wide100k/listing_name_unique` | 1.265 ms | 1.198 ms | +5.6% | 2 runs | 1.192 ms → 1.205 ms |
| `tui/wide100k/listing_size_allocated` | 3.561 ms | 3.048 ms | +16.8% | **Check slowdown** | 3.037 ms → 3.059 ms |
| `tui/wide100k/listing_size_unique` | 3.628 ms | 3.05 ms | +18.9% | **Check slowdown** | 3.055 ms → 3.046 ms |
| `tui/wide100k/local_filter_keystroke` | 7.208 ms | 5.88 ms | +22.6% | **Check slowdown** | 5.959 ms → 5.801 ms |
| `tui/wide100k/open_dir` | 3.892 ms | 3.079 ms | +26.4% | **Check slowdown** | 3.14 ms → 3.018 ms |
