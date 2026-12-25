## Sweep performance · macOS 15 arm64

`939d0f93e192` · 2026-12-25T14:23:50+00:00 · Apple M1 (Virtual) (3 CPUs) · rustc 1.100.1 (20ddd0171 2026-11-25)

175 measured, 175 compared, **25 possible slowdowns**. Build and discovery took 206.68 s, measurements took 274.15 s.

Recent matching main runs (oldest first) — `0a3e307b5f49` (2026-12-24)

### Review these changes

- darwin_scan/Fstatat/1 +55.0% (27.15 ms → 42.08 ms)
- engine/workers/1 +56.3% (9.785 ms → 15.29 ms)
- policy/100k/assess_artifacts +48.9% (218.7 µs → 325.6 µs)
- policy/100k/assess_point_x1000 +68.8% (691.9 µs → 1.168 ms)
- policy/100k/assessor_new +15.5% (64.68 µs → 74.7 µs)
- policy/400k/assess_artifacts +60.6% (600 µs → 963.5 µs)
- policy/400k/assess_point_x1000 +76.3% (1.732 ms → 3.054 ms)
- policy/400k/assessor_new +57.4% (175.4 µs → 276.1 µs)
- policy/800k/assess_artifacts +32.1% (2.157 ms → 2.849 ms)
- policy/800k/assess_point_x1000 +65.3% (2.774 ms → 4.584 ms)
- policy/800k/assessor_new +50.7% (596 µs → 898.4 µs)
- policy/deep_nesting/assess_points_x1 +50.7% (3.938 µs → 5.936 µs)
- policy/deep_nesting/assessor_new +24.5% (27 µs → 33.63 µs)
- policy/many_labels/assess_points_x1 +33.7% (1.126 ms → 1.506 ms)
- policy/nested_roots/assess_points_x1 +35.2% (3.928 µs → 5.312 µs)
- policy/nested_roots/assessor_new +18.8% (48.05 µs → 57.07 µs)
- policy/nested_worktrees/assess_top +28.9% (478.8 ns → 617.3 ns)
- policy/nested_worktrees/assessor_new +38.3% (16.58 ms → 22.94 ms)
- tui/100k/rescan/path_only_carry_10k +17.7% (3.828 ms → 4.504 ms)
- tui/1m/largest_files_45mb +16.5% (13.77 ms → 16.04 ms)
- tui/1m/select_toggle_sync_totals +17.0% (455.6 ns → 532.9 ns)
- tui/500k/rescan/capture_and_reconcile_100k +42.3% (35.31 ms → 50.24 ms)
- tui/500k/rescan/capture_and_reconcile_10k +27.9% (6.429 ms → 8.222 ms)
- tui/500k/rescan/path_only_carry_10k +30.9% (6.809 ms → 8.913 ms)
- tui/review/prepare_and_publish +20.4% (13.23 ms → 15.93 ms)

Lower is faster. Review increases of at least 15% that clear the uncertainty and historical variability checks. Timing is advisory.

| Benchmark | Median | Reference | Change | Evidence |
|---|---:|---:|---:|---|
| `classify/100k/analysis` | 11.79 ms | 13.73 ms | -14.1% | 1 run |
| `classify/100k/cancel_before_start` | 18.05 µs | 24.02 µs | -24.8% | 1 run |
| `classify/100k/classify` | 3.615 ms | 4.817 ms | -25.0% | 1 run |
| `classify/100k/contributors_inferred` | 9.534 µs | 11.68 µs | -18.4% | 1 run |
| `classify/100k/effective_lookup_x1000` | 76.52 µs | 111.3 µs | -31.2% | 1 run |
| `classify/100k/grouped_report` | 3.506 µs | 3.582 µs | -2.1% | 1 run |
| `classify/100k/grouped_report_filtered` | 4.224 µs | 4.696 µs | -10.1% | 1 run |
| `classify/100k/summary` | 4.292 ms | 4.185 ms | +2.6% | 1 run |
| `classify/400k/analysis` | 39.92 ms | 46.74 ms | -14.6% | 1 run |
| `classify/400k/cancel_before_start` | 27.24 µs | 25.39 µs | +7.3% | 1 run |
| `classify/400k/classify` | 10.42 ms | 13.1 ms | -20.5% | 1 run |
| `classify/400k/contributors_inferred` | 44.98 µs | 47.64 µs | -5.6% | 1 run |
| `classify/400k/effective_lookup_x1000` | 147 µs | 163.6 µs | -10.1% | 1 run |
| `classify/400k/grouped_report` | 7.788 µs | 9.177 µs | -15.1% | 1 run |
| `classify/400k/grouped_report_filtered` | 10.27 µs | 13.17 µs | -22.0% | 1 run |
| `classify/400k/summary` | 15.18 ms | 21.45 ms | -29.2% | 1 run |
| `classify/800k/analysis` | 92.58 ms | 124.2 ms | -25.5% | 1 run |
| `classify/800k/cancel_before_start` | 23.76 µs | 30.34 µs | -21.7% | 1 run |
| `classify/800k/classify` | 30.69 ms | 33.85 ms | -9.3% | 1 run |
| `classify/800k/contributors_inferred` | 134.7 µs | 143.3 µs | -6.0% | 1 run |
| `classify/800k/effective_lookup_x1000` | 149.6 µs | 191.7 µs | -22.0% | 1 run |
| `classify/800k/grouped_report` | 24.82 µs | 31.12 µs | -20.2% | 1 run |
| `classify/800k/grouped_report_filtered` | 37.75 µs | 38.36 µs | -1.6% | 1 run |
| `classify/800k/summary` | 38.23 ms | 46.87 ms | -18.4% | 1 run |
| `classify/explorer/artifacts_regroup` | 30.02 µs | 31.5 µs | -4.7% | 1 run |
| `classify/explorer/artifacts_unclassified_toggle` | 15.71 µs | 16.52 µs | -4.9% | 1 run |
| `classify/explorer/artifacts_view_frame_200x60` | 289.7 µs | 270 µs | +7.3% | 1 run |
| `classify/explorer/explorer_frame_with_labels_200x60` | 314.1 µs | 311.7 µs | +0.8% | 1 run |
| `classify/explorer/listing_ecosystem_filter` | 1.016 ms | 957.2 µs | +6.2% | 1 run |
| `classify/explorer/listing_no_label_filter` | 117.1 µs | 121.4 µs | -3.5% | 1 run |
| `classify/explorer/listing_unclassified_filter` | 1.016 ms | 888.7 µs | +14.3% | 1 run |
| `classify/locations/broad_home` | 670.6 µs | 577 µs | +16.2% | 1 run |
| `classify/locations/narrow_dir_root` | 49.53 µs | 38.88 µs | +27.4% | 1 run |
| `classify/locations/narrow_file_root` | 50.94 µs | 40.12 µs | +27.0% | 1 run |
| `classify/locations/overlapping_roots` | 2.159 ms | 1.906 ms | +13.3% | 1 run |
| `classify/locations/wildcard_var_folders` | 3.173 ms | 2.88 ms | +10.2% | 1 run |
| `classify/nested/analysis` | 50.99 ms | 55.65 ms | -8.4% | 1 run |
| `classify/nested/classify` | 7.403 ms | 7.177 ms | +3.2% | 1 run |
| `classify/nested/contributors_inferred` | 643.4 µs | 525 µs | +22.6% | 1 run |
| `classify/nested/grouped_report_filtered_by_confidence` | 291.6 µs | 276.3 µs | +5.5% | 1 run |
| `classify/nested/grouped_report_filtered_by_ecosystem` | 294.7 µs | 281.7 µs | +4.6% | 1 run |
| `classify/nested/grouped_report_filtered_by_kind` | 298.6 µs | 273.4 µs | +9.2% | 1 run |
| `classify/nested/grouped_report_filtered_by_location` | 309.3 µs | 318.3 µs | -2.8% | 1 run |
| `classify/nested/summary` | 28.08 ms | 25.9 ms | +8.4% | 1 run |
| `classify/wide/child_tags` | 56.33 µs | 62.05 µs | -9.2% | 1 run |
| `classify/wide/classify` | 211 µs | 266 µs | -20.7% | 1 run |
| `darwin_scan/Bulk/1` | 27.96 ms | 27.21 ms | +2.8% | 1 run |
| `darwin_scan/Bulk/8` | 19.56 ms | 21.95 ms | -10.9% | 1 run |
| `darwin_scan/Fstatat/1` | 42.08 ms | 27.15 ms | +55.0% | **Check slowdown** |
| `darwin_scan/Fstatat/8` | 23.08 ms | 25.58 ms | -9.8% | 1 run |
| `engine/workers/1` | 15.29 ms | 9.785 ms | +56.3% | **Check slowdown** |
| `engine/workers/16` | 12.58 ms | 30.14 ms | -58.3% | 1 run |
| `engine/workers/4` | 13.98 ms | 45.08 ms | -69.0% | 1 run |
| `finalize/files_top50` | 4.74 ms | 5.395 ms | -12.1% | 1 run |
| `finalize/finish` | 2.679 ms | 3.047 ms | -12.1% | 1 run |
| `finalize/finish_with_mounts` | 2.551 ms | 3.355 ms | -24.0% | 1 run |
| `finalize/report_depth2_json` | 124.2 µs | 126.2 µs | -1.6% | 1 run |
| `overlapping_roots/nested` | 5.865 ms | 5.548 ms | +5.7% | 1 run |
| `overlapping_roots/single` | 5.504 ms | 6.019 ms | -8.5% | 1 run |
| `plan/aliases/build` | 159.1 µs | 238.1 µs | -33.2% | 1 run |
| `plan/competing/build` | 5.148 ms | 6.796 ms | -24.2% | 1 run |
| `plan/hard_links/build` | 6.473 ms | 8.414 ms | -23.1% | 1 run |
| `plan/hard_links/interrupt` | 3.21 ms | 4.243 ms | -24.3% | 1 run |
| `plan/hard_links/json` | 104.3 µs | 133.2 µs | -21.7% | 1 run |
| `plan/hard_links/report` | 1.735 ms | 2.106 ms | -17.6% | 1 run |
| `plan/hard_links/select_all_clear` | 311.7 ns | 413.7 ns | -24.7% | 1 run |
| `plan/hard_links/selection_totals` | 1.813 ms | 2.224 ms | -18.5% | 1 run |
| `plan/hard_links/text` | 36.36 µs | 43.96 µs | -17.3% | 1 run |
| `plan/home_diagnostics/build` | 3.222 ms | 3.119 ms | +3.3% | 1 run |
| `plan/home_diagnostics/full_json` | 7.881 ms | 7.609 ms | +3.6% | 1 run |
| `plan/home_diagnostics/full_report` | 3.461 ms | 3.477 ms | -0.5% | 1 run |
| `plan/home_diagnostics/limited_json` | 64.81 µs | 78.49 µs | -17.4% | 1 run |
| `plan/home_diagnostics/limited_report` | 38.56 µs | 40.07 µs | -3.8% | 1 run |
| `plan/home_diagnostics/limited_text` | 24.22 µs | 22.45 µs | +7.9% | 1 run |
| `plan/nested_units/build` | 52.71 µs | 82.61 µs | -36.2% | 1 run |
| `plan/no_candidates/build` | 6.791 µs | 8.364 µs | -18.8% | 1 run |
| `plan/workspace/build` | 890.1 µs | 1.111 ms | -19.9% | 1 run |
| `plan/workspace/interrupt` | 586.3 µs | 711.8 µs | -17.6% | 1 run |
| `plan/workspace/json` | 912.1 µs | 1.195 ms | -23.7% | 1 run |
| `plan/workspace/report` | 210.4 µs | 280.9 µs | -25.1% | 1 run |
| `plan/workspace/select_all_clear` | 2.338 µs | 3.244 µs | -27.9% | 1 run |
| `plan/workspace/selection_totals` | 2.285 µs | 3.342 µs | -31.6% | 1 run |
| `plan/workspace/text` | 347.2 µs | 453.8 µs | -23.5% | 1 run |
| `policy/100k/assess_artifacts` | 325.6 µs | 218.7 µs | +48.9% | **Check slowdown** |
| `policy/100k/assess_point_x1000` | 1.168 ms | 691.9 µs | +68.8% | **Check slowdown** |
| `policy/100k/assessor_new` | 74.7 µs | 64.68 µs | +15.5% | **Check slowdown** |
| `policy/400k/assess_artifacts` | 963.5 µs | 600 µs | +60.6% | **Check slowdown** |
| `policy/400k/assess_point_x1000` | 3.054 ms | 1.732 ms | +76.3% | **Check slowdown** |
| `policy/400k/assessor_new` | 276.1 µs | 175.4 µs | +57.4% | **Check slowdown** |
| `policy/800k/assess_artifacts` | 2.849 ms | 2.157 ms | +32.1% | **Check slowdown** |
| `policy/800k/assess_point_x1000` | 4.584 ms | 2.774 ms | +65.3% | **Check slowdown** |
| `policy/800k/assessor_new` | 898.4 µs | 596 µs | +50.7% | **Check slowdown** |
| `policy/alias_roots/assess_points_x1` | 4.255 µs | 4.403 µs | -3.4% | 1 run |
| `policy/alias_roots/assessor_new` | 99.51 µs | 108.3 µs | -8.1% | 1 run |
| `policy/boundaries/assess_points_x100` | 9.717 ms | 8.588 ms | +13.2% | 1 run |
| `policy/boundaries/assessor_new` | 1.18 ms | 1.165 ms | +1.3% | 1 run |
| `policy/collection_members/assess_points_x100` | 62.61 µs | 60.87 µs | +2.9% | 1 run |
| `policy/collection_members/assessor_new` | 858.7 ns | 943.4 ns | -9.0% | 1 run |
| `policy/deep_nesting/assess_points_x1` | 5.936 µs | 3.938 µs | +50.7% | **Check slowdown** |
| `policy/deep_nesting/assessor_new` | 33.63 µs | 27 µs | +24.5% | **Check slowdown** |
| `policy/interactive/browse_1000_x10` | 1.738 ms | 1.819 ms | -4.4% | 1 run |
| `policy/many_labels/assess_points_x1` | 1.506 ms | 1.126 ms | +33.7% | **Check slowdown** |
| `policy/many_labels/assessor_new` | 6.274 ms | 6.101 ms | +2.8% | 1 run |
| `policy/multi_attach/assess_points_x1` | 17.59 µs | 18.19 µs | -3.3% | 1 run |
| `policy/multi_attach/assessor_new` | 258.2 µs | 255.9 µs | +0.9% | 1 run |
| `policy/nested_roots/assess_points_x1` | 5.312 µs | 3.928 µs | +35.2% | **Check slowdown** |
| `policy/nested_roots/assessor_new` | 57.07 µs | 48.05 µs | +18.8% | **Check slowdown** |
| `policy/nested_worktrees/assess_top` | 617.3 ns | 478.8 ns | +28.9% | **Check slowdown** |
| `policy/nested_worktrees/assessor_new` | 22.94 ms | 16.58 ms | +38.3% | **Check slowdown** |
| `policy/registry_build` | 6.31 µs | 6.082 µs | +3.8% | 1 run |
| `render_depth2/json` | 100.1 µs | 106.7 µs | -6.1% | 1 run |
| `render_depth2/text` | 109.5 µs | 131.6 µs | -16.8% | 1 run |
| `tui/100k/cursor_move_and_frame_200x60` | 356.9 µs | 366.4 µs | -2.6% | 1 run |
| `tui/100k/details_scroll_and_frame_200x60` | 387.5 µs | 371 µs | +4.4% | 1 run |
| `tui/100k/enter_and_leave` | 781.7 ns | 844.7 ns | -7.5% | 1 run |
| `tui/100k/global_search_name` | 1.266 ms | 1.361 ms | -7.0% | 1 run |
| `tui/100k/global_search_path` | 3.027 ms | 3.266 ms | -7.3% | 1 run |
| `tui/100k/largest_files_45mb` | 1.241 ms | 1.324 ms | -6.3% | 1 run |
| `tui/100k/rescan/capture_and_reconcile_100k` | 35.09 ms | 29.84 ms | +17.6% | 1 run |
| `tui/100k/rescan/capture_and_reconcile_10k` | 4.36 ms | 3.835 ms | +13.7% | 1 run |
| `tui/100k/rescan/path_only_carry_100k` | 30.84 ms | 29.2 ms | +5.6% | 1 run |
| `tui/100k/rescan/path_only_carry_10k` | 4.504 ms | 3.828 ms | +17.7% | **Check slowdown** |
| `tui/100k/select_toggle_sync_totals` | 478.1 ns | 499.8 ns | -4.4% | 1 run |
| `tui/100k/selection_local_unique_everything` | 3.618 ms | 3.584 ms | +0.9% | 1 run |
| `tui/1m/cursor_move_and_frame_200x60` | 748.2 µs | 673.8 µs | +11.0% | 1 run |
| `tui/1m/details_scroll_and_frame_200x60` | 635.3 µs | 656.1 µs | -3.2% | 1 run |
| `tui/1m/enter_and_leave` | 3.744 µs | 3.309 µs | +13.1% | 1 run |
| `tui/1m/global_search_name` | 9.878 ms | 9.61 ms | +2.8% | 1 run |
| `tui/1m/global_search_path` | 30.46 ms | 28.2 ms | +8.0% | 1 run |
| `tui/1m/largest_files_45mb` | 16.04 ms | 13.77 ms | +16.5% | **Check slowdown** |
| `tui/1m/rescan/capture_and_reconcile_100k` | 45.75 ms | 45.54 ms | +0.5% | 1 run |
| `tui/1m/rescan/capture_and_reconcile_10k` | 8.771 ms | 8.018 ms | +9.4% | 1 run |
| `tui/1m/rescan/path_only_carry_100k` | 50.11 ms | 47.84 ms | +4.7% | 1 run |
| `tui/1m/rescan/path_only_carry_10k` | 9.353 ms | 8.905 ms | +5.0% | 1 run |
| `tui/1m/select_toggle_sync_totals` | 532.9 ns | 455.6 ns | +17.0% | **Check slowdown** |
| `tui/1m/selection_local_unique_everything` | 57.07 ms | 56.81 ms | +0.5% | 1 run |
| `tui/500k/cursor_move_and_frame_200x60` | 696.1 µs | 664.1 µs | +4.8% | 1 run |
| `tui/500k/details_scroll_and_frame_200x60` | 652.1 µs | 644.9 µs | +1.1% | 1 run |
| `tui/500k/enter_and_leave` | 2.166 µs | 2.066 µs | +4.8% | 1 run |
| `tui/500k/global_search_name` | 5.243 ms | 5.087 ms | +3.1% | 1 run |
| `tui/500k/global_search_path` | 15.26 ms | 14.18 ms | +7.6% | 1 run |
| `tui/500k/largest_files_45mb` | 7.376 ms | 6.781 ms | +8.8% | 1 run |
| `tui/500k/rescan/capture_and_reconcile_100k` | 50.24 ms | 35.31 ms | +42.3% | **Check slowdown** |
| `tui/500k/rescan/capture_and_reconcile_10k` | 8.222 ms | 6.429 ms | +27.9% | **Check slowdown** |
| `tui/500k/rescan/path_only_carry_100k` | 39.38 ms | 35.46 ms | +11.0% | 1 run |
| `tui/500k/rescan/path_only_carry_10k` | 8.913 ms | 6.809 ms | +30.9% | **Check slowdown** |
| `tui/500k/select_toggle_sync_totals` | 499.5 ns | 506.3 ns | -1.3% | 1 run |
| `tui/500k/selection_local_unique_everything` | 27.28 ms | 25.74 ms | +6.0% | 1 run |
| `tui/review/add_matching_input` | 22.4 µs | 20.67 µs | +8.4% | 1 run |
| `tui/review/cached_return` | 107 ns | 105.1 ns | +1.8% | 1 run |
| `tui/review/cursor_and_frame` | 535 µs | 465.3 µs | +15.0% | 1 run |
| `tui/review/diagnostic_page_keys` | 119.6 ns | 117.7 ns | +1.6% | 1 run |
| `tui/review/filter_diagnostics` | 85.06 µs | 81.37 µs | +4.5% | 1 run |
| `tui/review/hard_link_accounting` | 4.014 ms | 3.609 ms | +11.2% | 1 run |
| `tui/review/list_failure_and_recovery` | 14.09 µs | 14.81 µs | -4.9% | 1 run |
| `tui/review/open_existing_scan_end_to_end` | 13.21 ms | 13.04 ms | +1.3% | 1 run |
| `tui/review/planner_only` | 13.65 ms | 13.32 ms | +2.5% | 1 run |
| `tui/review/prepare_and_publish` | 15.93 ms | 13.23 ms | +20.4% | **Check slowdown** |
| `tui/review/rescan_invalidation` | 3.535 µs | 3.536 µs | -0.0% | 1 run |
| `tui/review/resize_open_details` | 25.94 µs | 25.48 µs | +1.8% | 1 run |
| `tui/review/same_list_refresh` | 13.4 µs | 13.36 µs | +0.3% | 1 run |
| `tui/review/toggle_input` | 202.3 ns | 185.5 ns | +9.1% | 1 run |
| `tui/wide100k/cursor_move_and_frame_200x60` | 688.5 µs | 692.3 µs | -0.5% | 1 run |
| `tui/wide100k/listing_entries_allocated` | 1.347 ms | 1.185 ms | +13.6% | 1 run |
| `tui/wide100k/listing_entries_unique` | 1.218 ms | 1.163 ms | +4.7% | 1 run |
| `tui/wide100k/listing_kind_allocated` | 7.256 ms | 7.237 ms | +0.3% | 1 run |
| `tui/wide100k/listing_kind_unique` | 7.195 ms | 7.421 ms | -3.0% | 1 run |
| `tui/wide100k/listing_modified_allocated` | 3.427 ms | 3.094 ms | +10.7% | 1 run |
| `tui/wide100k/listing_modified_unique` | 3.197 ms | 3.094 ms | +3.3% | 1 run |
| `tui/wide100k/listing_name_allocated` | 1.209 ms | 1.205 ms | +0.3% | 1 run |
| `tui/wide100k/listing_name_unique` | 1.205 ms | 1.192 ms | +1.1% | 1 run |
| `tui/wide100k/listing_size_allocated` | 3.059 ms | 3.037 ms | +0.7% | 1 run |
| `tui/wide100k/listing_size_unique` | 3.046 ms | 3.055 ms | -0.3% | 1 run |
| `tui/wide100k/local_filter_keystroke` | 5.801 ms | 5.959 ms | -2.7% | 1 run |
| `tui/wide100k/open_dir` | 3.018 ms | 3.14 ms | -3.9% | 1 run |
