## Sweep performance · Linux x86_64

`939d0f93e192` · 2026-12-25T14:21:55+00:00 · AMD EPYC 9V45 96-Core Processor (4 CPUs) · rustc 1.100.1 (20ddd0171 2026-11-25)

171 measured, 171 compared, **9 possible slowdowns**. Build and discovery took 119.77 s, measurements took 248.29 s.

Recent matching main runs (oldest first) — `0a3e307b5f49` (2026-12-24)

### Review these changes

- plan/home_diagnostics/full_json +19.0% (2.719 ms → 3.235 ms)
- policy/many_labels/assessor_new +29.0% (3.752 ms → 4.838 ms)
- policy/nested_worktrees/assessor_new +66.3% (11.26 ms → 18.73 ms)
- tui/1m/largest_files_45mb +15.1% (8.97 ms → 10.32 ms)
- tui/1m/rescan/capture_and_reconcile_10k +110.8% (3.428 ms → 7.227 ms)
- tui/1m/rescan/path_only_carry_10k +127.7% (3.5 ms → 7.97 ms)
- tui/500k/rescan/capture_and_reconcile_100k +31.1% (31.14 ms → 40.81 ms)
- tui/500k/rescan/capture_and_reconcile_10k +127.4% (2.358 ms → 5.364 ms)
- tui/500k/rescan/path_only_carry_10k +116.3% (2.714 ms → 5.871 ms)

Lower is faster. Review increases of at least 15% that clear the uncertainty and historical variability checks. Timing is advisory.

| Benchmark | Median | Reference | Change | Evidence |
|---|---:|---:|---:|---|
| `classify/100k/analysis` | 7.772 ms | 7.219 ms | +7.7% | 1 run |
| `classify/100k/cancel_before_start` | 17.39 µs | 16.95 µs | +2.6% | 1 run |
| `classify/100k/classify` | 2.386 ms | 2.307 ms | +3.4% | 1 run |
| `classify/100k/contributors_inferred` | 6.384 µs | 6.401 µs | -0.3% | 1 run |
| `classify/100k/effective_lookup_x1000` | 72.44 µs | 73.21 µs | -1.1% | 1 run |
| `classify/100k/grouped_report` | 1.52 µs | 1.511 µs | +0.6% | 1 run |
| `classify/100k/grouped_report_filtered` | 1.688 µs | 1.714 µs | -1.5% | 1 run |
| `classify/100k/summary` | 2.395 ms | 2.464 ms | -2.8% | 1 run |
| `classify/400k/analysis` | 32.25 ms | 31.51 ms | +2.4% | 1 run |
| `classify/400k/cancel_before_start` | 17.23 µs | 16.97 µs | +1.5% | 1 run |
| `classify/400k/classify` | 8.802 ms | 8.415 ms | +4.6% | 1 run |
| `classify/400k/contributors_inferred` | 19.74 µs | 19.94 µs | -1.0% | 1 run |
| `classify/400k/effective_lookup_x1000` | 103.1 µs | 105.4 µs | -2.2% | 1 run |
| `classify/400k/grouped_report` | 4.098 µs | 4.135 µs | -0.9% | 1 run |
| `classify/400k/grouped_report_filtered` | 4.71 µs | 4.826 µs | -2.4% | 1 run |
| `classify/400k/summary` | 11.55 ms | 11.92 ms | -3.1% | 1 run |
| `classify/800k/analysis` | 67.91 ms | 67.8 ms | +0.2% | 1 run |
| `classify/800k/cancel_before_start` | 17.31 µs | 16.89 µs | +2.5% | 1 run |
| `classify/800k/classify` | 18.9 ms | 18.57 ms | +1.8% | 1 run |
| `classify/800k/contributors_inferred` | 68.58 µs | 67.76 µs | +1.2% | 1 run |
| `classify/800k/effective_lookup_x1000` | 118.4 µs | 120 µs | -1.3% | 1 run |
| `classify/800k/grouped_report` | 13.01 µs | 13.13 µs | -0.9% | 1 run |
| `classify/800k/grouped_report_filtered` | 15.09 µs | 15.21 µs | -0.8% | 1 run |
| `classify/800k/summary` | 25.43 ms | 26.08 ms | -2.5% | 1 run |
| `classify/explorer/artifacts_regroup` | 13.02 µs | 13.33 µs | -2.3% | 1 run |
| `classify/explorer/artifacts_unclassified_toggle` | 6.664 µs | 7.011 µs | -4.9% | 1 run |
| `classify/explorer/artifacts_view_frame_200x60` | 115.9 µs | 114.7 µs | +1.1% | 1 run |
| `classify/explorer/explorer_frame_with_labels_200x60` | 150.8 µs | 153.1 µs | -1.5% | 1 run |
| `classify/explorer/listing_ecosystem_filter` | 600 µs | 611.1 µs | -1.8% | 1 run |
| `classify/explorer/listing_no_label_filter` | 59.41 µs | 58.49 µs | +1.6% | 1 run |
| `classify/explorer/listing_unclassified_filter` | 593.5 µs | 601.4 µs | -1.3% | 1 run |
| `classify/locations/broad_home` | 337.3 µs | 331.2 µs | +1.8% | 1 run |
| `classify/locations/narrow_dir_root` | 24.7 µs | 24.74 µs | -0.2% | 1 run |
| `classify/locations/narrow_file_root` | 24.47 µs | 23.74 µs | +3.1% | 1 run |
| `classify/locations/overlapping_roots` | 901.9 µs | 886.6 µs | +1.7% | 1 run |
| `classify/locations/wildcard_var_folders` | 1.519 ms | 1.522 ms | -0.1% | 1 run |
| `classify/nested/analysis` | 29.12 ms | 28.25 ms | +3.1% | 1 run |
| `classify/nested/classify` | 4.08 ms | 3.688 ms | +10.6% | 1 run |
| `classify/nested/contributors_inferred` | 146.3 µs | 144.1 µs | +1.5% | 1 run |
| `classify/nested/grouped_report_filtered_by_confidence` | 152.9 µs | 154.1 µs | -0.7% | 1 run |
| `classify/nested/grouped_report_filtered_by_ecosystem` | 169.3 µs | 172 µs | -1.6% | 1 run |
| `classify/nested/grouped_report_filtered_by_kind` | 165.4 µs | 165.2 µs | +0.1% | 1 run |
| `classify/nested/grouped_report_filtered_by_location` | 143.8 µs | 150.7 µs | -4.5% | 1 run |
| `classify/nested/summary` | 14.78 ms | 14.8 ms | -0.1% | 1 run |
| `classify/wide/child_tags` | 28.66 µs | 29.64 µs | -3.3% | 1 run |
| `classify/wide/classify` | 88.09 µs | 89.21 µs | -1.3% | 1 run |
| `engine/workers/1` | 4.776 ms | 4.637 ms | +3.0% | 1 run |
| `engine/workers/16` | 5.292 ms | 5.242 ms | +0.9% | 1 run |
| `engine/workers/4` | 5.549 ms | 5 ms | +11.0% | 1 run |
| `finalize/files_top50` | 2.329 ms | 2.371 ms | -1.7% | 1 run |
| `finalize/finish` | 1.595 ms | 1.557 ms | +2.4% | 1 run |
| `finalize/finish_with_mounts` | 1.573 ms | 1.637 ms | -3.9% | 1 run |
| `finalize/report_depth2_json` | 41.74 µs | 43.29 µs | -3.6% | 1 run |
| `overlapping_roots/nested` | 2.346 ms | 2.48 ms | -5.4% | 1 run |
| `overlapping_roots/single` | 2.326 ms | 2.371 ms | -1.9% | 1 run |
| `plan/aliases/build` | 116.9 µs | 114.9 µs | +1.7% | 1 run |
| `plan/competing/build` | 3.986 ms | 4.036 ms | -1.2% | 1 run |
| `plan/hard_links/build` | 3.393 ms | 3.427 ms | -1.0% | 1 run |
| `plan/hard_links/interrupt` | 1.784 ms | 1.708 ms | +4.5% | 1 run |
| `plan/hard_links/json` | 49.47 µs | 50.01 µs | -1.1% | 1 run |
| `plan/hard_links/report` | 1.079 ms | 1.068 ms | +1.0% | 1 run |
| `plan/hard_links/select_all_clear` | 209.9 ns | 205.4 ns | +2.2% | 1 run |
| `plan/hard_links/selection_totals` | 1.045 ms | 1.057 ms | -1.2% | 1 run |
| `plan/hard_links/text` | 25.27 µs | 26.2 µs | -3.6% | 1 run |
| `plan/home_diagnostics/build` | 1.844 ms | 1.8 ms | +2.4% | 1 run |
| `plan/home_diagnostics/full_json` | 3.235 ms | 2.719 ms | +19.0% | **Check slowdown** |
| `plan/home_diagnostics/full_report` | 1.844 ms | 1.759 ms | +4.8% | 1 run |
| `plan/home_diagnostics/limited_json` | 31.67 µs | 30.39 µs | +4.2% | 1 run |
| `plan/home_diagnostics/limited_report` | 30.07 µs | 30.17 µs | -0.3% | 1 run |
| `plan/home_diagnostics/limited_text` | 16.22 µs | 16.44 µs | -1.4% | 1 run |
| `plan/nested_units/build` | 40.71 µs | 39.27 µs | +3.7% | 1 run |
| `plan/no_candidates/build` | 3.676 µs | 3.562 µs | +3.2% | 1 run |
| `plan/workspace/build` | 609.6 µs | 606.8 µs | +0.5% | 1 run |
| `plan/workspace/interrupt` | 440.5 µs | 443.3 µs | -0.6% | 1 run |
| `plan/workspace/json` | 477.2 µs | 469.6 µs | +1.6% | 1 run |
| `plan/workspace/report` | 182.8 µs | 183.9 µs | -0.6% | 1 run |
| `plan/workspace/select_all_clear` | 1.694 µs | 1.572 µs | +7.8% | 1 run |
| `plan/workspace/selection_totals` | 1.679 µs | 1.715 µs | -2.1% | 1 run |
| `plan/workspace/text` | 251 µs | 247.6 µs | +1.4% | 1 run |
| `policy/100k/assess_artifacts` | 170 µs | 167.6 µs | +1.4% | 1 run |
| `policy/100k/assess_point_x1000` | 587.4 µs | 579.3 µs | +1.4% | 1 run |
| `policy/100k/assessor_new` | 52.57 µs | 50.86 µs | +3.4% | 1 run |
| `policy/400k/assess_artifacts` | 471.1 µs | 481.4 µs | -2.1% | 1 run |
| `policy/400k/assess_point_x1000` | 1.252 ms | 1.226 ms | +2.1% | 1 run |
| `policy/400k/assessor_new` | 143.3 µs | 141.3 µs | +1.4% | 1 run |
| `policy/800k/assess_artifacts` | 1.705 ms | 1.637 ms | +4.1% | 1 run |
| `policy/800k/assess_point_x1000` | 2.175 ms | 2.179 ms | -0.2% | 1 run |
| `policy/800k/assessor_new` | 524.2 µs | 513.7 µs | +2.1% | 1 run |
| `policy/alias_roots/assess_points_x1` | 2.734 µs | 2.7 µs | +1.3% | 1 run |
| `policy/alias_roots/assessor_new` | 66.59 µs | 66.79 µs | -0.3% | 1 run |
| `policy/boundaries/assess_points_x100` | 5.684 ms | 5.654 ms | +0.5% | 1 run |
| `policy/boundaries/assessor_new` | 843.7 µs | 841.1 µs | +0.3% | 1 run |
| `policy/collection_members/assess_points_x100` | 39.76 µs | 39.33 µs | +1.1% | 1 run |
| `policy/collection_members/assessor_new` | 596.9 ns | 654.3 ns | -8.8% | 1 run |
| `policy/deep_nesting/assess_points_x1` | 3.678 µs | 3.508 µs | +4.8% | 1 run |
| `policy/deep_nesting/assessor_new` | 19.9 µs | 18.79 µs | +5.9% | 1 run |
| `policy/interactive/browse_1000_x10` | 1.394 ms | 1.364 ms | +2.2% | 1 run |
| `policy/many_labels/assess_points_x1` | 578.8 µs | 560.1 µs | +3.3% | 1 run |
| `policy/many_labels/assessor_new` | 4.838 ms | 3.752 ms | +29.0% | **Check slowdown** |
| `policy/multi_attach/assess_points_x1` | 11.82 µs | 11.67 µs | +1.3% | 1 run |
| `policy/multi_attach/assessor_new` | 179.5 µs | 181.6 µs | -1.1% | 1 run |
| `policy/nested_roots/assess_points_x1` | 2.757 µs | 2.706 µs | +1.9% | 1 run |
| `policy/nested_roots/assessor_new` | 36.04 µs | 35.91 µs | +0.4% | 1 run |
| `policy/nested_worktrees/assess_top` | 361.5 ns | 347.6 ns | +4.0% | 1 run |
| `policy/nested_worktrees/assessor_new` | 18.73 ms | 11.26 ms | +66.3% | **Check slowdown** |
| `policy/registry_build` | 3.396 µs | 3.226 µs | +5.3% | 1 run |
| `render_depth2/json` | 42.51 µs | 42.62 µs | -0.3% | 1 run |
| `render_depth2/text` | 77.84 µs | 75.56 µs | +3.0% | 1 run |
| `tui/100k/cursor_move_and_frame_200x60` | 231.8 µs | 225.4 µs | +2.8% | 1 run |
| `tui/100k/details_scroll_and_frame_200x60` | 251.3 µs | 245.2 µs | +2.5% | 1 run |
| `tui/100k/enter_and_leave` | 475.2 ns | 480.2 ns | -1.0% | 1 run |
| `tui/100k/global_search_name` | 1.007 ms | 988.6 µs | +1.9% | 1 run |
| `tui/100k/global_search_path` | 2.072 ms | 1.963 ms | +5.6% | 1 run |
| `tui/100k/largest_files_45mb` | 809.7 µs | 771.3 µs | +5.0% | 1 run |
| `tui/100k/rescan/capture_and_reconcile_100k` | 15.05 ms | 14.67 ms | +2.6% | 1 run |
| `tui/100k/rescan/capture_and_reconcile_10k` | 2.043 ms | 1.764 ms | +15.9% | 1 run |
| `tui/100k/rescan/path_only_carry_100k` | 15.96 ms | 15.13 ms | +5.5% | 1 run |
| `tui/100k/rescan/path_only_carry_10k` | 1.989 ms | 1.769 ms | +12.4% | 1 run |
| `tui/100k/select_toggle_sync_totals` | 301.3 ns | 293.9 ns | +2.5% | 1 run |
| `tui/100k/selection_local_unique_everything` | 2.593 ms | 2.567 ms | +1.0% | 1 run |
| `tui/1m/cursor_move_and_frame_200x60` | 476 µs | 453.5 µs | +5.0% | 1 run |
| `tui/1m/details_scroll_and_frame_200x60` | 440.9 µs | 416.3 µs | +5.9% | 1 run |
| `tui/1m/enter_and_leave` | 2.464 µs | 2.369 µs | +4.0% | 1 run |
| `tui/1m/global_search_name` | 8.622 ms | 8.121 ms | +6.2% | 1 run |
| `tui/1m/global_search_path` | 20.51 ms | 20.3 ms | +1.0% | 1 run |
| `tui/1m/largest_files_45mb` | 10.32 ms | 8.97 ms | +15.1% | **Check slowdown** |
| `tui/1m/rescan/capture_and_reconcile_100k` | 50.48 ms | 44.1 ms | +14.5% | 1 run |
| `tui/1m/rescan/capture_and_reconcile_10k` | 7.227 ms | 3.428 ms | +110.8% | **Check slowdown** |
| `tui/1m/rescan/path_only_carry_100k` | 52.74 ms | 52.17 ms | +1.1% | 1 run |
| `tui/1m/rescan/path_only_carry_10k` | 7.97 ms | 3.5 ms | +127.7% | **Check slowdown** |
| `tui/1m/select_toggle_sync_totals` | 306.8 ns | 295.6 ns | +3.8% | 1 run |
| `tui/1m/selection_local_unique_everything` | 40.15 ms | 38.63 ms | +3.9% | 1 run |
| `tui/500k/cursor_move_and_frame_200x60` | 466.8 µs | 440.3 µs | +6.0% | 1 run |
| `tui/500k/details_scroll_and_frame_200x60` | 433.5 µs | 420 µs | +3.2% | 1 run |
| `tui/500k/enter_and_leave` | 1.509 µs | 1.465 µs | +3.0% | 1 run |
| `tui/500k/global_search_name` | 4.414 ms | 4.319 ms | +2.2% | 1 run |
| `tui/500k/global_search_path` | 10.36 ms | 10.22 ms | +1.5% | 1 run |
| `tui/500k/largest_files_45mb` | 4.533 ms | 4.07 ms | +11.4% | 1 run |
| `tui/500k/rescan/capture_and_reconcile_100k` | 40.81 ms | 31.14 ms | +31.1% | **Check slowdown** |
| `tui/500k/rescan/capture_and_reconcile_10k` | 5.364 ms | 2.358 ms | +127.4% | **Check slowdown** |
| `tui/500k/rescan/path_only_carry_100k` | 44.4 ms | 41.81 ms | +6.2% | 1 run |
| `tui/500k/rescan/path_only_carry_10k` | 5.871 ms | 2.714 ms | +116.3% | **Check slowdown** |
| `tui/500k/select_toggle_sync_totals` | 304.4 ns | 291.8 ns | +4.3% | 1 run |
| `tui/500k/selection_local_unique_everything` | 18.22 ms | 18.05 ms | +1.0% | 1 run |
| `tui/review/add_matching_input` | 17.85 µs | 16.01 µs | +11.5% | 1 run |
| `tui/review/cached_return` | 98.91 ns | 96.8 ns | +2.2% | 1 run |
| `tui/review/cursor_and_frame` | 307.1 µs | 322.7 µs | -4.8% | 1 run |
| `tui/review/diagnostic_page_keys` | 112 ns | 102.5 ns | +9.3% | 1 run |
| `tui/review/filter_diagnostics` | 69.91 µs | 65.35 µs | +7.0% | 1 run |
| `tui/review/hard_link_accounting` | 2.376 ms | 2.314 ms | +2.7% | 1 run |
| `tui/review/list_failure_and_recovery` | 12.04 µs | 12.11 µs | -0.6% | 1 run |
| `tui/review/open_existing_scan_end_to_end` | 8.789 ms | 8.625 ms | +1.9% | 1 run |
| `tui/review/planner_only` | 8.785 ms | 8.889 ms | -1.2% | 1 run |
| `tui/review/prepare_and_publish` | 8.911 ms | 9.108 ms | -2.2% | 1 run |
| `tui/review/rescan_invalidation` | 2.527 µs | 2.485 µs | +1.7% | 1 run |
| `tui/review/resize_open_details` | 14.85 µs | 14.01 µs | +5.9% | 1 run |
| `tui/review/same_list_refresh` | 11.95 µs | 11.75 µs | +1.7% | 1 run |
| `tui/review/toggle_input` | 305.3 ns | 296.3 ns | +3.0% | 1 run |
| `tui/wide100k/cursor_move_and_frame_200x60` | 480.3 µs | 466.4 µs | +3.0% | 1 run |
| `tui/wide100k/listing_entries_allocated` | 699.5 µs | 686.9 µs | +1.8% | 1 run |
| `tui/wide100k/listing_entries_unique` | 687.4 µs | 695.3 µs | -1.1% | 1 run |
| `tui/wide100k/listing_kind_allocated` | 4.821 ms | 4.834 ms | -0.3% | 1 run |
| `tui/wide100k/listing_kind_unique` | 4.967 ms | 4.715 ms | +5.3% | 1 run |
| `tui/wide100k/listing_modified_allocated` | 2.557 ms | 2.414 ms | +5.9% | 1 run |
| `tui/wide100k/listing_modified_unique` | 2.502 ms | 2.456 ms | +1.9% | 1 run |
| `tui/wide100k/listing_name_allocated` | 701.8 µs | 667.1 µs | +5.2% | 1 run |
| `tui/wide100k/listing_name_unique` | 703.9 µs | 656.9 µs | +7.1% | 1 run |
| `tui/wide100k/listing_size_allocated` | 2.253 ms | 2.193 ms | +2.7% | 1 run |
| `tui/wide100k/listing_size_unique` | 2.258 ms | 2.21 ms | +2.2% | 1 run |
| `tui/wide100k/local_filter_keystroke` | 4.443 ms | 4.33 ms | +2.6% | 1 run |
| `tui/wide100k/open_dir` | 2.255 ms | 2.252 ms | +0.2% | 1 run |
