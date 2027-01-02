## Sweep performance · Linux x86_64

`55759db3658d` · 2027-01-02T14:06:28+00:00 · AMD EPYC 9V45 96-Core Processor (4 CPUs) · rustc 1.100.1 (20ddd0171 2026-11-25)

171 measured, 62 compared, **0 possible slowdowns**. Build and discovery took 103.55 s, measurements took 248.65 s.

Recent matching main runs (oldest first) — `0a3e307b5f49` (2026-12-24), `939d0f93e192` (2026-12-25), `5b6734ba0d96` (2026-12-27)

Lower is faster. Review increases of at least 15% that clear the uncertainty and historical variability checks. Timing is advisory.

| Benchmark | Median | Reference | Change | Evidence | Prior medians, oldest first |
|---|---:|---:|---:|---|---|
| `classify/100k/analysis` | 6.847 ms | — | — | No comparable baseline | — → — → — |
| `classify/100k/cancel_before_start` | 15.82 µs | — | — | No comparable baseline | — → — → — |
| `classify/100k/classify` | 2.174 ms | — | — | No comparable baseline | — → — → — |
| `classify/100k/contributors_inferred` | 6.085 µs | — | — | No comparable baseline | — → — → — |
| `classify/100k/effective_lookup_x1000` | 68.33 µs | — | — | No comparable baseline | — → — → — |
| `classify/100k/grouped_report` | 1.439 µs | — | — | No comparable baseline | — → — → — |
| `classify/100k/grouped_report_filtered` | 1.534 µs | — | — | No comparable baseline | — → — → — |
| `classify/100k/summary` | 2.227 ms | — | — | No comparable baseline | — → — → — |
| `classify/400k/analysis` | 29.15 ms | — | — | No comparable baseline | — → — → — |
| `classify/400k/cancel_before_start` | 15.6 µs | — | — | No comparable baseline | — → — → — |
| `classify/400k/classify` | 7.562 ms | — | — | No comparable baseline | — → — → — |
| `classify/400k/contributors_inferred` | 18.82 µs | — | — | No comparable baseline | — → — → — |
| `classify/400k/effective_lookup_x1000` | 98.46 µs | — | — | No comparable baseline | — → — → — |
| `classify/400k/grouped_report` | 3.901 µs | — | — | No comparable baseline | — → — → — |
| `classify/400k/grouped_report_filtered` | 4.332 µs | — | — | No comparable baseline | — → — → — |
| `classify/400k/summary` | 10.75 ms | — | — | No comparable baseline | — → — → — |
| `classify/800k/analysis` | 63.24 ms | — | — | No comparable baseline | — → — → — |
| `classify/800k/cancel_before_start` | 15.68 µs | — | — | No comparable baseline | — → — → — |
| `classify/800k/classify` | 16.97 ms | — | — | No comparable baseline | — → — → — |
| `classify/800k/contributors_inferred` | 61.14 µs | — | — | No comparable baseline | — → — → — |
| `classify/800k/effective_lookup_x1000` | 112.2 µs | — | — | No comparable baseline | — → — → — |
| `classify/800k/grouped_report` | 12.16 µs | — | — | No comparable baseline | — → — → — |
| `classify/800k/grouped_report_filtered` | 13.82 µs | — | — | No comparable baseline | — → — → — |
| `classify/800k/summary` | 23.43 ms | — | — | No comparable baseline | — → — → — |
| `classify/explorer/artifacts_regroup` | 12.6 µs | — | — | No comparable baseline | — → — → — |
| `classify/explorer/artifacts_unclassified_toggle` | 6.539 µs | — | — | No comparable baseline | — → — → — |
| `classify/explorer/artifacts_view_frame_200x60` | 108.2 µs | — | — | No comparable baseline | — → — → — |
| `classify/explorer/explorer_frame_with_labels_200x60` | 141.8 µs | — | — | No comparable baseline | — → — → — |
| `classify/explorer/listing_ecosystem_filter` | 562.7 µs | — | — | No comparable baseline | — → — → — |
| `classify/explorer/listing_no_label_filter` | 61.13 µs | — | — | No comparable baseline | — → — → — |
| `classify/explorer/listing_unclassified_filter` | 550.4 µs | — | — | No comparable baseline | — → — → — |
| `classify/locations/broad_home` | 309.7 µs | — | — | No comparable baseline | — → — → — |
| `classify/locations/narrow_dir_root` | 23.44 µs | — | — | No comparable baseline | — → — → — |
| `classify/locations/narrow_file_root` | 23 µs | — | — | No comparable baseline | — → — → — |
| `classify/locations/overlapping_roots` | 839.5 µs | — | — | No comparable baseline | — → — → — |
| `classify/locations/wildcard_var_folders` | 1.401 ms | — | — | No comparable baseline | — → — → — |
| `classify/nested/analysis` | 25.69 ms | — | — | No comparable baseline | — → — → — |
| `classify/nested/classify` | 3.376 ms | — | — | No comparable baseline | — → — → — |
| `classify/nested/contributors_inferred` | 136.8 µs | — | — | No comparable baseline | — → — → — |
| `classify/nested/grouped_report_filtered_by_confidence` | 146.7 µs | — | — | No comparable baseline | — → — → — |
| `classify/nested/grouped_report_filtered_by_ecosystem` | 159.7 µs | — | — | No comparable baseline | — → — → — |
| `classify/nested/grouped_report_filtered_by_kind` | 155.4 µs | — | — | No comparable baseline | — → — → — |
| `classify/nested/grouped_report_filtered_by_location` | 143.9 µs | — | — | No comparable baseline | — → — → — |
| `classify/nested/summary` | 13.14 ms | — | — | No comparable baseline | — → — → — |
| `classify/wide/child_tags` | 26.8 µs | — | — | No comparable baseline | — → — → — |
| `classify/wide/classify` | 80.2 µs | — | — | No comparable baseline | — → — → — |
| `engine/workers/1` | 4.05 ms | 4.776 ms | -15.2% | 3 runs | 4.637 ms → 4.776 ms → 5.128 ms |
| `engine/workers/16` | 4.964 ms | 5.292 ms | -6.2% | 3 runs | 5.242 ms → 5.292 ms → 6.259 ms |
| `engine/workers/4` | 4.973 ms | 5.549 ms | -10.4% | 3 runs | 5 ms → 5.549 ms → 6.454 ms |
| `finalize/files_top50` | 2.23 ms | 2.371 ms | -5.9% | 3 runs | 2.371 ms → 2.329 ms → 2.782 ms |
| `finalize/finish` | 1.562 ms | 1.595 ms | -2.1% | 3 runs | 1.557 ms → 1.595 ms → 1.881 ms |
| `finalize/finish_with_mounts` | 1.606 ms | 1.637 ms | -1.9% | 3 runs | 1.637 ms → 1.573 ms → 1.937 ms |
| `finalize/report_depth2_json` | 44.09 µs | 43.29 µs | +1.9% | 3 runs | 43.29 µs → 41.74 µs → 50.32 µs |
| `overlapping_roots/nested` | 2.181 ms | 2.48 ms | -12.1% | 3 runs | 2.48 ms → 2.346 ms → 2.873 ms |
| `overlapping_roots/single` | 2.241 ms | 2.371 ms | -5.5% | 3 runs | 2.371 ms → 2.326 ms → 2.859 ms |
| `plan/aliases/build` | 113.3 µs | 116.9 µs | -3.1% | 3 runs | 114.9 µs → 116.9 µs → 141.7 µs |
| `plan/competing/build` | 3.531 ms | 4.036 ms | -12.5% | 3 runs | 4.036 ms → 3.986 ms → 4.982 ms |
| `plan/hard_links/build` | 3.199 ms | 3.427 ms | -6.6% | 3 runs | 3.427 ms → 3.393 ms → 4.174 ms |
| `plan/hard_links/interrupt` | 1.648 ms | 1.784 ms | -7.7% | 3 runs | 1.708 ms → 1.784 ms → 2.087 ms |
| `plan/hard_links/json` | 48.4 µs | 50.01 µs | -3.2% | 3 runs | 50.01 µs → 49.47 µs → 58.89 µs |
| `plan/hard_links/report` | 1.008 ms | 1.079 ms | -6.6% | 3 runs | 1.068 ms → 1.079 ms → 1.269 ms |
| `plan/hard_links/select_all_clear` | 200.2 ns | 209.9 ns | -4.6% | 3 runs | 205.4 ns → 209.9 ns → 258 ns |
| `plan/hard_links/selection_totals` | 986.6 µs | 1.057 ms | -6.7% | 3 runs | 1.057 ms → 1.045 ms → 1.243 ms |
| `plan/hard_links/text` | 23.49 µs | 26.2 µs | -10.4% | 3 runs | 26.2 µs → 25.27 µs → 30.18 µs |
| `plan/home_diagnostics/build` | 1.609 ms | 1.844 ms | -12.7% | 3 runs | 1.8 ms → 1.844 ms → 2.04 ms |
| `plan/home_diagnostics/full_json` | 2.723 ms | 3.235 ms | -15.8% | 3 runs | 2.719 ms → 3.235 ms → 3.344 ms |
| `plan/home_diagnostics/full_report` | 1.746 ms | 1.844 ms | -5.3% | 3 runs | 1.759 ms → 1.844 ms → 2.119 ms |
| `plan/home_diagnostics/limited_json` | 29.88 µs | 31.67 µs | -5.7% | 3 runs | 30.39 µs → 31.67 µs → 37.37 µs |
| `plan/home_diagnostics/limited_report` | 28.87 µs | 30.17 µs | -4.3% | 3 runs | 30.17 µs → 30.07 µs → 36.31 µs |
| `plan/home_diagnostics/limited_text` | 15.66 µs | 16.44 µs | -4.8% | 3 runs | 16.44 µs → 16.22 µs → 20.01 µs |
| `plan/nested_units/build` | 38.23 µs | 40.71 µs | -6.1% | 3 runs | 39.27 µs → 40.71 µs → 48.37 µs |
| `plan/no_candidates/build` | 3.019 µs | 3.676 µs | -17.9% | 3 runs | 3.562 µs → 3.676 µs → 4.313 µs |
| `plan/workspace/build` | 569.1 µs | 609.6 µs | -6.6% | 3 runs | 606.8 µs → 609.6 µs → 731.5 µs |
| `plan/workspace/interrupt` | 414.8 µs | 443.3 µs | -6.4% | 3 runs | 443.3 µs → 440.5 µs → 531.9 µs |
| `plan/workspace/json` | 461.2 µs | 477.2 µs | -3.4% | 3 runs | 469.6 µs → 477.2 µs → 580.1 µs |
| `plan/workspace/report` | 184.1 µs | 183.9 µs | +0.1% | 3 runs | 183.9 µs → 182.8 µs → 217.2 µs |
| `plan/workspace/select_all_clear` | 1.647 µs | 1.694 µs | -2.8% | 3 runs | 1.572 µs → 1.694 µs → 2.106 µs |
| `plan/workspace/selection_totals` | 1.633 µs | 1.715 µs | -4.8% | 3 runs | 1.715 µs → 1.679 µs → 2.101 µs |
| `plan/workspace/text` | 235.3 µs | 251 µs | -6.2% | 3 runs | 247.6 µs → 251 µs → 295.7 µs |
| `policy/100k/assess_artifacts` | 164.7 µs | 170 µs | -3.1% | 3 runs | 167.6 µs → 170 µs → 205.3 µs |
| `policy/100k/assess_point_x1000` | 566.7 µs | 587.4 µs | -3.5% | 3 runs | 579.3 µs → 587.4 µs → 701.6 µs |
| `policy/100k/assessor_new` | 49.57 µs | 52.57 µs | -5.7% | 3 runs | 50.86 µs → 52.57 µs → 61.93 µs |
| `policy/400k/assess_artifacts` | 456 µs | 481.4 µs | -5.3% | 3 runs | 481.4 µs → 471.1 µs → 581.9 µs |
| `policy/400k/assess_point_x1000` | 1.197 ms | 1.252 ms | -4.4% | 3 runs | 1.226 ms → 1.252 ms → 1.523 ms |
| `policy/400k/assessor_new` | 137.9 µs | 143.3 µs | -3.8% | 3 runs | 141.3 µs → 143.3 µs → 173.3 µs |
| `policy/800k/assess_artifacts` | 1.623 ms | 1.705 ms | -4.8% | 3 runs | 1.637 ms → 1.705 ms → 2.051 ms |
| `policy/800k/assess_point_x1000` | 2.081 ms | 2.179 ms | -4.5% | 3 runs | 2.179 ms → 2.175 ms → 2.629 ms |
| `policy/800k/assessor_new` | 490.9 µs | 524.2 µs | -6.4% | 3 runs | 513.7 µs → 524.2 µs → 620.7 µs |
| `policy/alias_roots/assess_points_x1` | 2.556 µs | 2.734 µs | -6.5% | 3 runs | 2.7 µs → 2.734 µs → 3.209 µs |
| `policy/alias_roots/assessor_new` | 54.29 µs | 66.79 µs | -18.7% | 3 runs | 66.79 µs → 66.59 µs → 72.5 µs |
| `policy/boundaries/assess_points_x100` | 5.372 ms | 5.684 ms | -5.5% | 3 runs | 5.654 ms → 5.684 ms → 6.82 ms |
| `policy/boundaries/assessor_new` | 804 µs | 843.7 µs | -4.7% | 3 runs | 841.1 µs → 843.7 µs → 989 µs |
| `policy/collection_members/assess_points_x100` | 39.59 µs | 39.76 µs | -0.4% | 3 runs | 39.33 µs → 39.76 µs → 48.13 µs |
| `policy/collection_members/assessor_new` | 559.9 ns | 654.3 ns | -14.4% | 3 runs | 654.3 ns → 596.9 ns → 736.9 ns |
| `policy/deep_nesting/assess_points_x1` | 3.482 µs | 3.678 µs | -5.3% | 3 runs | 3.508 µs → 3.678 µs → 4.402 µs |
| `policy/deep_nesting/assessor_new` | 18.44 µs | 19.9 µs | -7.3% | 3 runs | 18.79 µs → 19.9 µs → 23 µs |
| `policy/interactive/browse_1000_x10` | 1.296 ms | 1.394 ms | -7.0% | 3 runs | 1.364 ms → 1.394 ms → 1.604 ms |
| `policy/many_labels/assess_points_x1` | 543.1 µs | 578.8 µs | -6.2% | 3 runs | 560.1 µs → 578.8 µs → 659.8 µs |
| `policy/many_labels/assessor_new` | 3.657 ms | 4.655 ms | -21.4% | 3 runs | 3.752 ms → 4.838 ms → 4.655 ms |
| `policy/multi_attach/assess_points_x1` | 11.01 µs | 11.82 µs | -6.9% | 3 runs | 11.67 µs → 11.82 µs → 14.07 µs |
| `policy/multi_attach/assessor_new` | 172.1 µs | 181.6 µs | -5.2% | 3 runs | 181.6 µs → 179.5 µs → 216.8 µs |
| `policy/nested_roots/assess_points_x1` | 2.568 µs | 2.757 µs | -6.9% | 3 runs | 2.706 µs → 2.757 µs → 3.221 µs |
| `policy/nested_roots/assessor_new` | 34.98 µs | 36.04 µs | -3.0% | 3 runs | 35.91 µs → 36.04 µs → 43.37 µs |
| `policy/nested_worktrees/assess_top` | 338.7 ns | 361.5 ns | -6.3% | 3 runs | 347.6 ns → 361.5 ns → 427.2 ns |
| `policy/nested_worktrees/assessor_new` | 10.48 ms | 18.1 ms | -42.1% | 3 runs | 11.26 ms → 18.73 ms → 18.1 ms |
| `policy/registry_build` | 3.046 µs | 3.396 µs | -10.3% | 3 runs | 3.226 µs → 3.396 µs → 4.05 µs |
| `render_depth2/json` | 43.07 µs | 42.62 µs | +1.0% | 3 runs | 42.62 µs → 42.51 µs → 49.82 µs |
| `render_depth2/text` | 77.06 µs | 77.84 µs | -1.0% | 3 runs | 75.56 µs → 77.84 µs → 91.5 µs |
| `tui/100k/cursor_move_and_frame_200x60` | 217.8 µs | — | — | No comparable baseline | — → — → — |
| `tui/100k/details_scroll_and_frame_200x60` | 241.2 µs | — | — | No comparable baseline | — → — → — |
| `tui/100k/enter_and_leave` | 528.2 ns | — | — | No comparable baseline | — → — → — |
| `tui/100k/global_search_name` | 943.7 µs | — | — | No comparable baseline | — → — → — |
| `tui/100k/global_search_path` | 1.913 ms | — | — | No comparable baseline | — → — → — |
| `tui/100k/largest_files_45mb` | 767.6 µs | — | — | No comparable baseline | — → — → — |
| `tui/100k/rescan/capture_and_reconcile_100k` | 13.85 ms | — | — | No comparable baseline | — → — → — |
| `tui/100k/rescan/capture_and_reconcile_10k` | 1.715 ms | — | — | No comparable baseline | — → — → — |
| `tui/100k/rescan/path_only_carry_100k` | 14.21 ms | — | — | No comparable baseline | — → — → — |
| `tui/100k/rescan/path_only_carry_10k` | 1.693 ms | — | — | No comparable baseline | — → — → — |
| `tui/100k/select_toggle_sync_totals` | 289.7 ns | — | — | No comparable baseline | — → — → — |
| `tui/100k/selection_local_unique_everything` | 2.456 ms | — | — | No comparable baseline | — → — → — |
| `tui/1m/cursor_move_and_frame_200x60` | 432.8 µs | — | — | No comparable baseline | — → — → — |
| `tui/1m/details_scroll_and_frame_200x60` | 414.4 µs | — | — | No comparable baseline | — → — → — |
| `tui/1m/enter_and_leave` | 2.431 µs | — | — | No comparable baseline | — → — → — |
| `tui/1m/global_search_name` | 7.902 ms | — | — | No comparable baseline | — → — → — |
| `tui/1m/global_search_path` | 19.6 ms | — | — | No comparable baseline | — → — → — |
| `tui/1m/largest_files_45mb` | 8.34 ms | — | — | No comparable baseline | — → — → — |
| `tui/1m/rescan/capture_and_reconcile_100k` | 40.95 ms | — | — | No comparable baseline | — → — → — |
| `tui/1m/rescan/capture_and_reconcile_10k` | 2.486 ms | — | — | No comparable baseline | — → — → — |
| `tui/1m/rescan/path_only_carry_100k` | 40.57 ms | — | — | No comparable baseline | — → — → — |
| `tui/1m/rescan/path_only_carry_10k` | 2.504 ms | — | — | No comparable baseline | — → — → — |
| `tui/1m/select_toggle_sync_totals` | 286.7 ns | — | — | No comparable baseline | — → — → — |
| `tui/1m/selection_local_unique_everything` | 36.89 ms | — | — | No comparable baseline | — → — → — |
| `tui/500k/cursor_move_and_frame_200x60` | 422.2 µs | — | — | No comparable baseline | — → — → — |
| `tui/500k/details_scroll_and_frame_200x60` | 411.4 µs | — | — | No comparable baseline | — → — → — |
| `tui/500k/enter_and_leave` | 1.443 µs | — | — | No comparable baseline | — → — → — |
| `tui/500k/global_search_name` | 4.084 ms | — | — | No comparable baseline | — → — → — |
| `tui/500k/global_search_path` | 9.743 ms | — | — | No comparable baseline | — → — → — |
| `tui/500k/largest_files_45mb` | 3.762 ms | — | — | No comparable baseline | — → — → — |
| `tui/500k/rescan/capture_and_reconcile_100k` | 32.82 ms | — | — | No comparable baseline | — → — → — |
| `tui/500k/rescan/capture_and_reconcile_10k` | 2.225 ms | — | — | No comparable baseline | — → — → — |
| `tui/500k/rescan/path_only_carry_100k` | 33.3 ms | — | — | No comparable baseline | — → — → — |
| `tui/500k/rescan/path_only_carry_10k` | 2.325 ms | — | — | No comparable baseline | — → — → — |
| `tui/500k/select_toggle_sync_totals` | 290 ns | — | — | No comparable baseline | — → — → — |
| `tui/500k/selection_local_unique_everything` | 17.16 ms | — | — | No comparable baseline | — → — → — |
| `tui/review/add_matching_input` | 13.75 µs | — | — | No comparable baseline | — → — → — |
| `tui/review/cached_return` | 95.21 ns | — | — | No comparable baseline | — → — → — |
| `tui/review/cursor_and_frame` | 292.1 µs | — | — | No comparable baseline | — → — → — |
| `tui/review/diagnostic_page_keys` | 91.67 ns | — | — | No comparable baseline | — → — → — |
| `tui/review/filter_diagnostics` | 62.55 µs | — | — | No comparable baseline | — → — → — |
| `tui/review/hard_link_accounting` | 2.171 ms | — | — | No comparable baseline | — → — → — |
| `tui/review/list_failure_and_recovery` | 12.29 µs | — | — | No comparable baseline | — → — → — |
| `tui/review/open_existing_scan_end_to_end` | 7.827 ms | — | — | No comparable baseline | — → — → — |
| `tui/review/planner_only` | 7.805 ms | — | — | No comparable baseline | — → — → — |
| `tui/review/prepare_and_publish` | 7.876 ms | — | — | No comparable baseline | — → — → — |
| `tui/review/rescan_invalidation` | 2.475 µs | — | — | No comparable baseline | — → — → — |
| `tui/review/resize_open_details` | 14.11 µs | — | — | No comparable baseline | — → — → — |
| `tui/review/same_list_refresh` | 12.05 µs | — | — | No comparable baseline | — → — → — |
| `tui/review/toggle_input` | 280.2 ns | — | — | No comparable baseline | — → — → — |
| `tui/wide100k/cursor_move_and_frame_200x60` | 441.4 µs | — | — | No comparable baseline | — → — → — |
| `tui/wide100k/listing_entries_allocated` | 677.2 µs | — | — | No comparable baseline | — → — → — |
| `tui/wide100k/listing_entries_unique` | 677.5 µs | — | — | No comparable baseline | — → — → — |
| `tui/wide100k/listing_kind_allocated` | 4.875 ms | — | — | No comparable baseline | — → — → — |
| `tui/wide100k/listing_kind_unique` | 4.868 ms | — | — | No comparable baseline | — → — → — |
| `tui/wide100k/listing_modified_allocated` | 2.369 ms | — | — | No comparable baseline | — → — → — |
| `tui/wide100k/listing_modified_unique` | 2.351 ms | — | — | No comparable baseline | — → — → — |
| `tui/wide100k/listing_name_allocated` | 636.5 µs | — | — | No comparable baseline | — → — → — |
| `tui/wide100k/listing_name_unique` | 636.1 µs | — | — | No comparable baseline | — → — → — |
| `tui/wide100k/listing_size_allocated` | 2.146 ms | — | — | No comparable baseline | — → — → — |
| `tui/wide100k/listing_size_unique` | 2.12 ms | — | — | No comparable baseline | — → — → — |
| `tui/wide100k/local_filter_keystroke` | 4.321 ms | — | — | No comparable baseline | — → — → — |
| `tui/wide100k/open_dir` | 2.147 ms | — | — | No comparable baseline | — → — → — |
