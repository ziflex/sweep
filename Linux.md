## Sweep performance · Linux x86_64

`5b6734ba0d96` · 2026-12-27T14:01:49+00:00 · AMD EPYC 9V45 96-Core Processor (4 CPUs) · rustc 1.100.1 (20ddd0171 2026-11-25)

171 measured, 171 compared, **144 possible slowdowns**. Build and discovery took 126.14 s, measurements took 247.04 s.

Recent matching main runs (oldest first) — `0a3e307b5f49` (2026-12-24), `939d0f93e192` (2026-12-25)

### Review these changes

- classify/100k/analysis +20.8% (7.495 ms → 9.058 ms)
- classify/100k/cancel_before_start +16.5% (17.17 µs → 20 µs)
- classify/100k/classify +16.8% (2.347 ms → 2.742 ms)
- classify/100k/contributors_inferred +17.9% (6.393 µs → 7.536 µs)
- classify/100k/effective_lookup_x1000 +18.6% (72.82 µs → 86.39 µs)
- classify/100k/grouped_report +20.3% (1.516 µs → 1.823 µs)
- classify/100k/grouped_report_filtered +18.5% (1.701 µs → 2.015 µs)
- classify/100k/summary +15.3% (2.429 ms → 2.801 ms)
- classify/400k/analysis +16.9% (31.88 ms → 37.28 ms)
- classify/400k/cancel_before_start +17.9% (17.1 µs → 20.16 µs)
- classify/400k/contributors_inferred +22.2% (19.84 µs → 24.24 µs)
- classify/400k/effective_lookup_x1000 +16.3% (104.2 µs → 121.3 µs)
- classify/400k/grouped_report +19.0% (4.116 µs → 4.9 µs)
- classify/400k/grouped_report_filtered +18.2% (4.768 µs → 5.638 µs)
- classify/800k/analysis +15.3% (67.85 ms → 78.25 ms)
- classify/800k/cancel_before_start +19.2% (17.1 µs → 20.38 µs)
- classify/800k/classify +15.1% (18.74 ms → 21.57 ms)
- classify/800k/contributors_inferred +19.8% (68.17 µs → 81.68 µs)
- classify/800k/effective_lookup_x1000 +17.7% (119.2 µs → 140.2 µs)
- classify/800k/grouped_report +16.6% (13.07 µs → 15.24 µs)
- classify/800k/grouped_report_filtered +16.8% (15.15 µs → 17.7 µs)
- classify/explorer/artifacts_regroup +18.8% (13.17 µs → 15.65 µs)
- classify/explorer/artifacts_unclassified_toggle +19.7% (6.838 µs → 8.187 µs)
- classify/explorer/artifacts_view_frame_200x60 +20.1% (115.3 µs → 138.5 µs)
- classify/explorer/listing_ecosystem_filter +15.7% (605.6 µs → 700.3 µs)
- classify/explorer/listing_no_label_filter +18.8% (58.95 µs → 70.05 µs)
- classify/locations/broad_home +19.5% (334.3 µs → 399.3 µs)
- classify/locations/narrow_dir_root +19.5% (24.72 µs → 29.53 µs)
- classify/locations/overlapping_roots +16.4% (894.2 µs → 1.041 ms)
- classify/locations/wildcard_var_folders +17.2% (1.52 ms → 1.782 ms)
- classify/nested/classify +18.6% (3.884 ms → 4.608 ms)
- classify/nested/contributors_inferred +21.7% (145.2 µs → 176.6 µs)
- classify/nested/grouped_report_filtered_by_confidence +20.1% (153.5 µs → 184.4 µs)
- classify/nested/grouped_report_filtered_by_ecosystem +17.2% (170.6 µs → 199.9 µs)
- classify/nested/grouped_report_filtered_by_kind +19.1% (165.3 µs → 197 µs)
- classify/nested/grouped_report_filtered_by_location +22.9% (147.3 µs → 181 µs)
- classify/wide/child_tags +15.6% (29.15 µs → 33.7 µs)
- classify/wide/classify +24.4% (88.65 µs → 110.3 µs)
- engine/workers/16 +18.8% (5.267 ms → 6.259 ms)
- engine/workers/4 +22.4% (5.274 ms → 6.454 ms)
- finalize/files_top50 +18.4% (2.35 ms → 2.782 ms)
- finalize/finish +19.3% (1.576 ms → 1.881 ms)
- finalize/finish_with_mounts +20.7% (1.605 ms → 1.937 ms)
- finalize/report_depth2_json +18.4% (42.51 µs → 50.32 µs)
- overlapping_roots/nested +19.1% (2.413 ms → 2.873 ms)
- overlapping_roots/single +21.8% (2.348 ms → 2.859 ms)
- plan/aliases/build +22.3% (115.9 µs → 141.7 µs)
- plan/competing/build +24.2% (4.011 ms → 4.982 ms)
- plan/hard_links/build +22.4% (3.41 ms → 4.174 ms)
- plan/hard_links/interrupt +19.5% (1.746 ms → 2.087 ms)
- plan/hard_links/json +18.4% (49.74 µs → 58.89 µs)
- plan/hard_links/report +18.2% (1.074 ms → 1.269 ms)
- plan/hard_links/select_all_clear +24.2% (207.7 ns → 258 ns)
- plan/hard_links/selection_totals +18.3% (1.051 ms → 1.243 ms)
- plan/hard_links/text +17.3% (25.74 µs → 30.18 µs)
- plan/home_diagnostics/full_report +17.7% (1.801 ms → 2.119 ms)
- plan/home_diagnostics/limited_json +20.4% (31.03 µs → 37.37 µs)
- plan/home_diagnostics/limited_report +20.5% (30.12 µs → 36.31 µs)
- plan/home_diagnostics/limited_text +22.5% (16.33 µs → 20.01 µs)
- plan/nested_units/build +20.9% (39.99 µs → 48.37 µs)
- plan/no_candidates/build +19.2% (3.619 µs → 4.313 µs)
- plan/workspace/build +20.3% (608.2 µs → 731.5 µs)
- plan/workspace/interrupt +20.4% (441.9 µs → 531.9 µs)
- plan/workspace/json +22.5% (473.4 µs → 580.1 µs)
- plan/workspace/report +18.5% (183.3 µs → 217.2 µs)
- plan/workspace/select_all_clear +28.9% (1.633 µs → 2.106 µs)
- plan/workspace/selection_totals +23.8% (1.697 µs → 2.101 µs)
- plan/workspace/text +18.6% (249.3 µs → 295.7 µs)
- policy/100k/assess_artifacts +21.6% (168.8 µs → 205.3 µs)
- policy/100k/assess_point_x1000 +20.3% (583.3 µs → 701.6 µs)
- policy/100k/assessor_new +19.8% (51.72 µs → 61.93 µs)
- policy/400k/assess_artifacts +22.2% (476.3 µs → 581.9 µs)
- policy/400k/assess_point_x1000 +22.9% (1.239 ms → 1.523 ms)
- policy/400k/assessor_new +21.8% (142.3 µs → 173.3 µs)
- policy/800k/assess_artifacts +22.7% (1.671 ms → 2.051 ms)
- policy/800k/assess_point_x1000 +20.8% (2.177 ms → 2.629 ms)
- policy/800k/assessor_new +19.6% (519 µs → 620.7 µs)
- policy/alias_roots/assess_points_x1 +18.1% (2.717 µs → 3.209 µs)
- policy/boundaries/assess_points_x100 +20.3% (5.669 ms → 6.82 ms)
- policy/boundaries/assessor_new +17.4% (842.4 µs → 989 µs)
- policy/collection_members/assess_points_x100 +21.7% (39.54 µs → 48.13 µs)
- policy/collection_members/assessor_new +17.8% (625.6 ns → 736.9 ns)
- policy/deep_nesting/assess_points_x1 +22.5% (3.593 µs → 4.402 µs)
- policy/deep_nesting/assessor_new +18.9% (19.34 µs → 23 µs)
- policy/interactive/browse_1000_x10 +16.4% (1.379 ms → 1.604 ms)
- policy/many_labels/assess_points_x1 +15.9% (569.4 µs → 659.8 µs)
- policy/multi_attach/assess_points_x1 +19.8% (11.75 µs → 14.07 µs)
- policy/multi_attach/assessor_new +20.1% (180.6 µs → 216.8 µs)
- policy/nested_roots/assess_points_x1 +17.9% (2.732 µs → 3.221 µs)
- policy/nested_roots/assessor_new +20.6% (35.97 µs → 43.37 µs)
- policy/nested_worktrees/assess_top +20.5% (354.5 ns → 427.2 ns)
- policy/registry_build +22.3% (3.311 µs → 4.05 µs)
- render_depth2/json +17.0% (42.57 µs → 49.82 µs)
- render_depth2/text +19.3% (76.7 µs → 91.5 µs)
- tui/100k/cursor_move_and_frame_200x60 +20.5% (228.6 µs → 275.6 µs)
- tui/100k/details_scroll_and_frame_200x60 +18.0% (248.2 µs → 293 µs)
- tui/100k/enter_and_leave +20.3% (477.7 ns → 574.8 ns)
- tui/100k/global_search_name +22.5% (997.8 µs → 1.222 ms)
- tui/100k/global_search_path +23.4% (2.018 ms → 2.49 ms)
- tui/100k/largest_files_45mb +23.0% (790.5 µs → 972 µs)
- tui/100k/rescan/capture_and_reconcile_100k +22.0% (14.86 ms → 18.13 ms)
- tui/100k/rescan/path_only_carry_100k +24.4% (15.55 ms → 19.34 ms)
- tui/100k/rescan/path_only_carry_10k +83.1% (1.879 ms → 3.439 ms)
- tui/100k/select_toggle_sync_totals +23.3% (297.6 ns → 366.9 ns)
- tui/100k/selection_local_unique_everything +21.1% (2.58 ms → 3.125 ms)
- tui/1m/cursor_move_and_frame_200x60 +15.9% (464.8 µs → 538.6 µs)
- tui/1m/details_scroll_and_frame_200x60 +15.4% (428.6 µs → 494.7 µs)
- tui/1m/enter_and_leave +21.0% (2.417 µs → 2.924 µs)
- tui/1m/global_search_name +17.1% (8.371 ms → 9.801 ms)
- tui/1m/global_search_path +18.4% (20.4 ms → 24.15 ms)
- tui/1m/select_toggle_sync_totals +16.0% (301.2 ns → 349.4 ns)
- tui/1m/selection_local_unique_everything +18.3% (39.39 ms → 46.59 ms)
- tui/500k/cursor_move_and_frame_200x60 +15.9% (453.5 µs → 525.5 µs)
- tui/500k/details_scroll_and_frame_200x60 +16.1% (426.7 µs → 495.5 µs)
- tui/500k/enter_and_leave +15.7% (1.487 µs → 1.719 µs)
- tui/500k/global_search_name +20.5% (4.366 ms → 5.261 ms)
- tui/500k/global_search_path +18.9% (10.29 ms → 12.24 ms)
- tui/500k/largest_files_45mb +24.9% (4.302 ms → 5.371 ms)
- tui/500k/rescan/path_only_carry_100k +15.9% (43.11 ms → 49.95 ms)
- tui/500k/select_toggle_sync_totals +16.2% (298.1 ns → 346.4 ns)
- tui/500k/selection_local_unique_everything +17.5% (18.13 ms → 21.3 ms)
- tui/review/add_matching_input +21.0% (16.93 µs → 20.49 µs)
- tui/review/cached_return +17.4% (97.86 ns → 114.9 ns)
- tui/review/cursor_and_frame +17.9% (314.9 µs → 371.3 µs)
- tui/review/diagnostic_page_keys +22.1% (107.2 ns → 130.9 ns)
- tui/review/hard_link_accounting +17.1% (2.345 ms → 2.746 ms)
- tui/review/list_failure_and_recovery +18.2% (12.08 µs → 14.28 µs)
- tui/review/open_existing_scan_end_to_end +20.1% (8.707 ms → 10.45 ms)
- tui/review/planner_only +20.5% (8.837 ms → 10.65 ms)
- tui/review/prepare_and_publish +22.8% (9.009 ms → 11.06 ms)
- tui/review/rescan_invalidation +18.5% (2.506 µs → 2.97 µs)
- tui/review/resize_open_details +20.2% (14.43 µs → 17.34 µs)
- tui/review/same_list_refresh +17.8% (11.85 µs → 13.96 µs)
- tui/review/toggle_input +17.0% (300.8 ns → 352 ns)
- tui/wide100k/cursor_move_and_frame_200x60 +15.4% (473.4 µs → 546.3 µs)
- tui/wide100k/listing_entries_allocated +17.0% (693.2 µs → 811.1 µs)
- tui/wide100k/listing_entries_unique +16.5% (691.4 µs → 805.2 µs)
- tui/wide100k/listing_kind_allocated +19.3% (4.828 ms → 5.758 ms)
- tui/wide100k/listing_kind_unique +18.0% (4.841 ms → 5.712 ms)
- tui/wide100k/listing_modified_unique +16.4% (2.479 ms → 2.885 ms)
- tui/wide100k/listing_size_allocated +17.7% (2.223 ms → 2.615 ms)
- tui/wide100k/listing_size_unique +15.6% (2.234 ms → 2.583 ms)
- tui/wide100k/local_filter_keystroke +18.7% (4.386 ms → 5.207 ms)
- tui/wide100k/open_dir +15.4% (2.254 ms → 2.601 ms)

Lower is faster. Review increases of at least 15% that clear the uncertainty and historical variability checks. Timing is advisory.

| Benchmark | Median | Reference | Change | Evidence | Prior medians, oldest first |
|---|---:|---:|---:|---|---|
| `classify/100k/analysis` | 9.058 ms | 7.495 ms | +20.8% | **Check slowdown** | 7.219 ms → 7.772 ms |
| `classify/100k/cancel_before_start` | 20 µs | 17.17 µs | +16.5% | **Check slowdown** | 16.95 µs → 17.39 µs |
| `classify/100k/classify` | 2.742 ms | 2.347 ms | +16.8% | **Check slowdown** | 2.307 ms → 2.386 ms |
| `classify/100k/contributors_inferred` | 7.536 µs | 6.393 µs | +17.9% | **Check slowdown** | 6.401 µs → 6.384 µs |
| `classify/100k/effective_lookup_x1000` | 86.39 µs | 72.82 µs | +18.6% | **Check slowdown** | 73.21 µs → 72.44 µs |
| `classify/100k/grouped_report` | 1.823 µs | 1.516 µs | +20.3% | **Check slowdown** | 1.511 µs → 1.52 µs |
| `classify/100k/grouped_report_filtered` | 2.015 µs | 1.701 µs | +18.5% | **Check slowdown** | 1.714 µs → 1.688 µs |
| `classify/100k/summary` | 2.801 ms | 2.429 ms | +15.3% | **Check slowdown** | 2.464 ms → 2.395 ms |
| `classify/400k/analysis` | 37.28 ms | 31.88 ms | +16.9% | **Check slowdown** | 31.51 ms → 32.25 ms |
| `classify/400k/cancel_before_start` | 20.16 µs | 17.1 µs | +17.9% | **Check slowdown** | 16.97 µs → 17.23 µs |
| `classify/400k/classify` | 9.846 ms | 8.608 ms | +14.4% | 2 runs | 8.415 ms → 8.802 ms |
| `classify/400k/contributors_inferred` | 24.24 µs | 19.84 µs | +22.2% | **Check slowdown** | 19.94 µs → 19.74 µs |
| `classify/400k/effective_lookup_x1000` | 121.3 µs | 104.2 µs | +16.3% | **Check slowdown** | 105.4 µs → 103.1 µs |
| `classify/400k/grouped_report` | 4.9 µs | 4.116 µs | +19.0% | **Check slowdown** | 4.135 µs → 4.098 µs |
| `classify/400k/grouped_report_filtered` | 5.638 µs | 4.768 µs | +18.2% | **Check slowdown** | 4.826 µs → 4.71 µs |
| `classify/400k/summary` | 13.41 ms | 11.73 ms | +14.3% | 2 runs | 11.92 ms → 11.55 ms |
| `classify/800k/analysis` | 78.25 ms | 67.85 ms | +15.3% | **Check slowdown** | 67.8 ms → 67.91 ms |
| `classify/800k/cancel_before_start` | 20.38 µs | 17.1 µs | +19.2% | **Check slowdown** | 16.89 µs → 17.31 µs |
| `classify/800k/classify` | 21.57 ms | 18.74 ms | +15.1% | **Check slowdown** | 18.57 ms → 18.9 ms |
| `classify/800k/contributors_inferred` | 81.68 µs | 68.17 µs | +19.8% | **Check slowdown** | 67.76 µs → 68.58 µs |
| `classify/800k/effective_lookup_x1000` | 140.2 µs | 119.2 µs | +17.7% | **Check slowdown** | 120 µs → 118.4 µs |
| `classify/800k/grouped_report` | 15.24 µs | 13.07 µs | +16.6% | **Check slowdown** | 13.13 µs → 13.01 µs |
| `classify/800k/grouped_report_filtered` | 17.7 µs | 15.15 µs | +16.8% | **Check slowdown** | 15.21 µs → 15.09 µs |
| `classify/800k/summary` | 28.72 ms | 25.76 ms | +11.5% | 2 runs | 26.08 ms → 25.43 ms |
| `classify/explorer/artifacts_regroup` | 15.65 µs | 13.17 µs | +18.8% | **Check slowdown** | 13.33 µs → 13.02 µs |
| `classify/explorer/artifacts_unclassified_toggle` | 8.187 µs | 6.838 µs | +19.7% | **Check slowdown** | 7.011 µs → 6.664 µs |
| `classify/explorer/artifacts_view_frame_200x60` | 138.5 µs | 115.3 µs | +20.1% | **Check slowdown** | 114.7 µs → 115.9 µs |
| `classify/explorer/explorer_frame_with_labels_200x60` | 177.7 µs | 152 µs | +16.9% | 2 runs | 153.1 µs → 150.8 µs |
| `classify/explorer/listing_ecosystem_filter` | 700.3 µs | 605.6 µs | +15.7% | **Check slowdown** | 611.1 µs → 600 µs |
| `classify/explorer/listing_no_label_filter` | 70.05 µs | 58.95 µs | +18.8% | **Check slowdown** | 58.49 µs → 59.41 µs |
| `classify/explorer/listing_unclassified_filter` | 683.1 µs | 597.5 µs | +14.3% | 2 runs | 601.4 µs → 593.5 µs |
| `classify/locations/broad_home` | 399.3 µs | 334.3 µs | +19.5% | **Check slowdown** | 331.2 µs → 337.3 µs |
| `classify/locations/narrow_dir_root` | 29.53 µs | 24.72 µs | +19.5% | **Check slowdown** | 24.74 µs → 24.7 µs |
| `classify/locations/narrow_file_root` | 27.55 µs | 24.11 µs | +14.3% | 2 runs | 23.74 µs → 24.47 µs |
| `classify/locations/overlapping_roots` | 1.041 ms | 894.2 µs | +16.4% | **Check slowdown** | 886.6 µs → 901.9 µs |
| `classify/locations/wildcard_var_folders` | 1.782 ms | 1.52 ms | +17.2% | **Check slowdown** | 1.522 ms → 1.519 ms |
| `classify/nested/analysis` | 32.88 ms | 28.68 ms | +14.6% | 2 runs | 28.25 ms → 29.12 ms |
| `classify/nested/classify` | 4.608 ms | 3.884 ms | +18.6% | **Check slowdown** | 3.688 ms → 4.08 ms |
| `classify/nested/contributors_inferred` | 176.6 µs | 145.2 µs | +21.7% | **Check slowdown** | 144.1 µs → 146.3 µs |
| `classify/nested/grouped_report_filtered_by_confidence` | 184.4 µs | 153.5 µs | +20.1% | **Check slowdown** | 154.1 µs → 152.9 µs |
| `classify/nested/grouped_report_filtered_by_ecosystem` | 199.9 µs | 170.6 µs | +17.2% | **Check slowdown** | 172 µs → 169.3 µs |
| `classify/nested/grouped_report_filtered_by_kind` | 197 µs | 165.3 µs | +19.1% | **Check slowdown** | 165.2 µs → 165.4 µs |
| `classify/nested/grouped_report_filtered_by_location` | 181 µs | 147.3 µs | +22.9% | **Check slowdown** | 150.7 µs → 143.8 µs |
| `classify/nested/summary` | 16.44 ms | 14.79 ms | +11.1% | 2 runs | 14.8 ms → 14.78 ms |
| `classify/wide/child_tags` | 33.7 µs | 29.15 µs | +15.6% | **Check slowdown** | 29.64 µs → 28.66 µs |
| `classify/wide/classify` | 110.3 µs | 88.65 µs | +24.4% | **Check slowdown** | 89.21 µs → 88.09 µs |
| `engine/workers/1` | 5.128 ms | 4.706 ms | +9.0% | 2 runs | 4.637 ms → 4.776 ms |
| `engine/workers/16` | 6.259 ms | 5.267 ms | +18.8% | **Check slowdown** | 5.242 ms → 5.292 ms |
| `engine/workers/4` | 6.454 ms | 5.274 ms | +22.4% | **Check slowdown** | 5 ms → 5.549 ms |
| `finalize/files_top50` | 2.782 ms | 2.35 ms | +18.4% | **Check slowdown** | 2.371 ms → 2.329 ms |
| `finalize/finish` | 1.881 ms | 1.576 ms | +19.3% | **Check slowdown** | 1.557 ms → 1.595 ms |
| `finalize/finish_with_mounts` | 1.937 ms | 1.605 ms | +20.7% | **Check slowdown** | 1.637 ms → 1.573 ms |
| `finalize/report_depth2_json` | 50.32 µs | 42.51 µs | +18.4% | **Check slowdown** | 43.29 µs → 41.74 µs |
| `overlapping_roots/nested` | 2.873 ms | 2.413 ms | +19.1% | **Check slowdown** | 2.48 ms → 2.346 ms |
| `overlapping_roots/single` | 2.859 ms | 2.348 ms | +21.8% | **Check slowdown** | 2.371 ms → 2.326 ms |
| `plan/aliases/build` | 141.7 µs | 115.9 µs | +22.3% | **Check slowdown** | 114.9 µs → 116.9 µs |
| `plan/competing/build` | 4.982 ms | 4.011 ms | +24.2% | **Check slowdown** | 4.036 ms → 3.986 ms |
| `plan/hard_links/build` | 4.174 ms | 3.41 ms | +22.4% | **Check slowdown** | 3.427 ms → 3.393 ms |
| `plan/hard_links/interrupt` | 2.087 ms | 1.746 ms | +19.5% | **Check slowdown** | 1.708 ms → 1.784 ms |
| `plan/hard_links/json` | 58.89 µs | 49.74 µs | +18.4% | **Check slowdown** | 50.01 µs → 49.47 µs |
| `plan/hard_links/report` | 1.269 ms | 1.074 ms | +18.2% | **Check slowdown** | 1.068 ms → 1.079 ms |
| `plan/hard_links/select_all_clear` | 258 ns | 207.7 ns | +24.2% | **Check slowdown** | 205.4 ns → 209.9 ns |
| `plan/hard_links/selection_totals` | 1.243 ms | 1.051 ms | +18.3% | **Check slowdown** | 1.057 ms → 1.045 ms |
| `plan/hard_links/text` | 30.18 µs | 25.74 µs | +17.3% | **Check slowdown** | 26.2 µs → 25.27 µs |
| `plan/home_diagnostics/build` | 2.04 ms | 1.822 ms | +12.0% | 2 runs | 1.8 ms → 1.844 ms |
| `plan/home_diagnostics/full_json` | 3.344 ms | 2.977 ms | +12.3% | 2 runs | 2.719 ms → 3.235 ms |
| `plan/home_diagnostics/full_report` | 2.119 ms | 1.801 ms | +17.7% | **Check slowdown** | 1.759 ms → 1.844 ms |
| `plan/home_diagnostics/limited_json` | 37.37 µs | 31.03 µs | +20.4% | **Check slowdown** | 30.39 µs → 31.67 µs |
| `plan/home_diagnostics/limited_report` | 36.31 µs | 30.12 µs | +20.5% | **Check slowdown** | 30.17 µs → 30.07 µs |
| `plan/home_diagnostics/limited_text` | 20.01 µs | 16.33 µs | +22.5% | **Check slowdown** | 16.44 µs → 16.22 µs |
| `plan/nested_units/build` | 48.37 µs | 39.99 µs | +20.9% | **Check slowdown** | 39.27 µs → 40.71 µs |
| `plan/no_candidates/build` | 4.313 µs | 3.619 µs | +19.2% | **Check slowdown** | 3.562 µs → 3.676 µs |
| `plan/workspace/build` | 731.5 µs | 608.2 µs | +20.3% | **Check slowdown** | 606.8 µs → 609.6 µs |
| `plan/workspace/interrupt` | 531.9 µs | 441.9 µs | +20.4% | **Check slowdown** | 443.3 µs → 440.5 µs |
| `plan/workspace/json` | 580.1 µs | 473.4 µs | +22.5% | **Check slowdown** | 469.6 µs → 477.2 µs |
| `plan/workspace/report` | 217.2 µs | 183.3 µs | +18.5% | **Check slowdown** | 183.9 µs → 182.8 µs |
| `plan/workspace/select_all_clear` | 2.106 µs | 1.633 µs | +28.9% | **Check slowdown** | 1.572 µs → 1.694 µs |
| `plan/workspace/selection_totals` | 2.101 µs | 1.697 µs | +23.8% | **Check slowdown** | 1.715 µs → 1.679 µs |
| `plan/workspace/text` | 295.7 µs | 249.3 µs | +18.6% | **Check slowdown** | 247.6 µs → 251 µs |
| `policy/100k/assess_artifacts` | 205.3 µs | 168.8 µs | +21.6% | **Check slowdown** | 167.6 µs → 170 µs |
| `policy/100k/assess_point_x1000` | 701.6 µs | 583.3 µs | +20.3% | **Check slowdown** | 579.3 µs → 587.4 µs |
| `policy/100k/assessor_new` | 61.93 µs | 51.72 µs | +19.8% | **Check slowdown** | 50.86 µs → 52.57 µs |
| `policy/400k/assess_artifacts` | 581.9 µs | 476.3 µs | +22.2% | **Check slowdown** | 481.4 µs → 471.1 µs |
| `policy/400k/assess_point_x1000` | 1.523 ms | 1.239 ms | +22.9% | **Check slowdown** | 1.226 ms → 1.252 ms |
| `policy/400k/assessor_new` | 173.3 µs | 142.3 µs | +21.8% | **Check slowdown** | 141.3 µs → 143.3 µs |
| `policy/800k/assess_artifacts` | 2.051 ms | 1.671 ms | +22.7% | **Check slowdown** | 1.637 ms → 1.705 ms |
| `policy/800k/assess_point_x1000` | 2.629 ms | 2.177 ms | +20.8% | **Check slowdown** | 2.179 ms → 2.175 ms |
| `policy/800k/assessor_new` | 620.7 µs | 519 µs | +19.6% | **Check slowdown** | 513.7 µs → 524.2 µs |
| `policy/alias_roots/assess_points_x1` | 3.209 µs | 2.717 µs | +18.1% | **Check slowdown** | 2.7 µs → 2.734 µs |
| `policy/alias_roots/assessor_new` | 72.5 µs | 66.69 µs | +8.7% | 2 runs | 66.79 µs → 66.59 µs |
| `policy/boundaries/assess_points_x100` | 6.82 ms | 5.669 ms | +20.3% | **Check slowdown** | 5.654 ms → 5.684 ms |
| `policy/boundaries/assessor_new` | 989 µs | 842.4 µs | +17.4% | **Check slowdown** | 841.1 µs → 843.7 µs |
| `policy/collection_members/assess_points_x100` | 48.13 µs | 39.54 µs | +21.7% | **Check slowdown** | 39.33 µs → 39.76 µs |
| `policy/collection_members/assessor_new` | 736.9 ns | 625.6 ns | +17.8% | **Check slowdown** | 654.3 ns → 596.9 ns |
| `policy/deep_nesting/assess_points_x1` | 4.402 µs | 3.593 µs | +22.5% | **Check slowdown** | 3.508 µs → 3.678 µs |
| `policy/deep_nesting/assessor_new` | 23 µs | 19.34 µs | +18.9% | **Check slowdown** | 18.79 µs → 19.9 µs |
| `policy/interactive/browse_1000_x10` | 1.604 ms | 1.379 ms | +16.4% | **Check slowdown** | 1.364 ms → 1.394 ms |
| `policy/many_labels/assess_points_x1` | 659.8 µs | 569.4 µs | +15.9% | **Check slowdown** | 560.1 µs → 578.8 µs |
| `policy/many_labels/assessor_new` | 4.655 ms | 4.295 ms | +8.4% | 2 runs | 3.752 ms → 4.838 ms |
| `policy/multi_attach/assess_points_x1` | 14.07 µs | 11.75 µs | +19.8% | **Check slowdown** | 11.67 µs → 11.82 µs |
| `policy/multi_attach/assessor_new` | 216.8 µs | 180.6 µs | +20.1% | **Check slowdown** | 181.6 µs → 179.5 µs |
| `policy/nested_roots/assess_points_x1` | 3.221 µs | 2.732 µs | +17.9% | **Check slowdown** | 2.706 µs → 2.757 µs |
| `policy/nested_roots/assessor_new` | 43.37 µs | 35.97 µs | +20.6% | **Check slowdown** | 35.91 µs → 36.04 µs |
| `policy/nested_worktrees/assess_top` | 427.2 ns | 354.5 ns | +20.5% | **Check slowdown** | 347.6 ns → 361.5 ns |
| `policy/nested_worktrees/assessor_new` | 18.1 ms | 14.99 ms | +20.7% | 2 runs | 11.26 ms → 18.73 ms |
| `policy/registry_build` | 4.05 µs | 3.311 µs | +22.3% | **Check slowdown** | 3.226 µs → 3.396 µs |
| `render_depth2/json` | 49.82 µs | 42.57 µs | +17.0% | **Check slowdown** | 42.62 µs → 42.51 µs |
| `render_depth2/text` | 91.5 µs | 76.7 µs | +19.3% | **Check slowdown** | 75.56 µs → 77.84 µs |
| `tui/100k/cursor_move_and_frame_200x60` | 275.6 µs | 228.6 µs | +20.5% | **Check slowdown** | 225.4 µs → 231.8 µs |
| `tui/100k/details_scroll_and_frame_200x60` | 293 µs | 248.2 µs | +18.0% | **Check slowdown** | 245.2 µs → 251.3 µs |
| `tui/100k/enter_and_leave` | 574.8 ns | 477.7 ns | +20.3% | **Check slowdown** | 480.2 ns → 475.2 ns |
| `tui/100k/global_search_name` | 1.222 ms | 997.8 µs | +22.5% | **Check slowdown** | 988.6 µs → 1.007 ms |
| `tui/100k/global_search_path` | 2.49 ms | 2.018 ms | +23.4% | **Check slowdown** | 1.963 ms → 2.072 ms |
| `tui/100k/largest_files_45mb` | 972 µs | 790.5 µs | +23.0% | **Check slowdown** | 771.3 µs → 809.7 µs |
| `tui/100k/rescan/capture_and_reconcile_100k` | 18.13 ms | 14.86 ms | +22.0% | **Check slowdown** | 14.67 ms → 15.05 ms |
| `tui/100k/rescan/capture_and_reconcile_10k` | 2.313 ms | 1.903 ms | +21.5% | 2 runs | 1.764 ms → 2.043 ms |
| `tui/100k/rescan/path_only_carry_100k` | 19.34 ms | 15.55 ms | +24.4% | **Check slowdown** | 15.13 ms → 15.96 ms |
| `tui/100k/rescan/path_only_carry_10k` | 3.439 ms | 1.879 ms | +83.1% | **Check slowdown** | 1.769 ms → 1.989 ms |
| `tui/100k/select_toggle_sync_totals` | 366.9 ns | 297.6 ns | +23.3% | **Check slowdown** | 293.9 ns → 301.3 ns |
| `tui/100k/selection_local_unique_everything` | 3.125 ms | 2.58 ms | +21.1% | **Check slowdown** | 2.567 ms → 2.593 ms |
| `tui/1m/cursor_move_and_frame_200x60` | 538.6 µs | 464.8 µs | +15.9% | **Check slowdown** | 453.5 µs → 476 µs |
| `tui/1m/details_scroll_and_frame_200x60` | 494.7 µs | 428.6 µs | +15.4% | **Check slowdown** | 416.3 µs → 440.9 µs |
| `tui/1m/enter_and_leave` | 2.924 µs | 2.417 µs | +21.0% | **Check slowdown** | 2.369 µs → 2.464 µs |
| `tui/1m/global_search_name` | 9.801 ms | 8.371 ms | +17.1% | **Check slowdown** | 8.121 ms → 8.622 ms |
| `tui/1m/global_search_path` | 24.15 ms | 20.4 ms | +18.4% | **Check slowdown** | 20.3 ms → 20.51 ms |
| `tui/1m/largest_files_45mb` | 11.55 ms | 9.645 ms | +19.8% | 2 runs | 8.97 ms → 10.32 ms |
| `tui/1m/rescan/capture_and_reconcile_100k` | 48.51 ms | 47.29 ms | +2.6% | 2 runs | 44.1 ms → 50.48 ms |
| `tui/1m/rescan/capture_and_reconcile_10k` | 5.669 ms | 5.328 ms | +6.4% | 2 runs | 3.428 ms → 7.227 ms |
| `tui/1m/rescan/path_only_carry_100k` | 57.31 ms | 52.45 ms | +9.3% | 2 runs | 52.17 ms → 52.74 ms |
| `tui/1m/rescan/path_only_carry_10k` | 7.5 ms | 5.735 ms | +30.8% | 2 runs | 3.5 ms → 7.97 ms |
| `tui/1m/select_toggle_sync_totals` | 349.4 ns | 301.2 ns | +16.0% | **Check slowdown** | 295.6 ns → 306.8 ns |
| `tui/1m/selection_local_unique_everything` | 46.59 ms | 39.39 ms | +18.3% | **Check slowdown** | 38.63 ms → 40.15 ms |
| `tui/500k/cursor_move_and_frame_200x60` | 525.5 µs | 453.5 µs | +15.9% | **Check slowdown** | 440.3 µs → 466.8 µs |
| `tui/500k/details_scroll_and_frame_200x60` | 495.5 µs | 426.7 µs | +16.1% | **Check slowdown** | 420 µs → 433.5 µs |
| `tui/500k/enter_and_leave` | 1.719 µs | 1.487 µs | +15.7% | **Check slowdown** | 1.465 µs → 1.509 µs |
| `tui/500k/global_search_name` | 5.261 ms | 4.366 ms | +20.5% | **Check slowdown** | 4.319 ms → 4.414 ms |
| `tui/500k/global_search_path` | 12.24 ms | 10.29 ms | +18.9% | **Check slowdown** | 10.22 ms → 10.36 ms |
| `tui/500k/largest_files_45mb` | 5.371 ms | 4.302 ms | +24.9% | **Check slowdown** | 4.07 ms → 4.533 ms |
| `tui/500k/rescan/capture_and_reconcile_100k` | 37.07 ms | 35.97 ms | +3.0% | 2 runs | 31.14 ms → 40.81 ms |
| `tui/500k/rescan/capture_and_reconcile_10k` | 3.731 ms | 3.861 ms | -3.4% | 2 runs | 2.358 ms → 5.364 ms |
| `tui/500k/rescan/path_only_carry_100k` | 49.95 ms | 43.11 ms | +15.9% | **Check slowdown** | 41.81 ms → 44.4 ms |
| `tui/500k/rescan/path_only_carry_10k` | 4.578 ms | 4.292 ms | +6.7% | 2 runs | 2.714 ms → 5.871 ms |
| `tui/500k/select_toggle_sync_totals` | 346.4 ns | 298.1 ns | +16.2% | **Check slowdown** | 291.8 ns → 304.4 ns |
| `tui/500k/selection_local_unique_everything` | 21.3 ms | 18.13 ms | +17.5% | **Check slowdown** | 18.05 ms → 18.22 ms |
| `tui/review/add_matching_input` | 20.49 µs | 16.93 µs | +21.0% | **Check slowdown** | 16.01 µs → 17.85 µs |
| `tui/review/cached_return` | 114.9 ns | 97.86 ns | +17.4% | **Check slowdown** | 96.8 ns → 98.91 ns |
| `tui/review/cursor_and_frame` | 371.3 µs | 314.9 µs | +17.9% | **Check slowdown** | 322.7 µs → 307.1 µs |
| `tui/review/diagnostic_page_keys` | 130.9 ns | 107.2 ns | +22.1% | **Check slowdown** | 102.5 ns → 112 ns |
| `tui/review/filter_diagnostics` | 77.19 µs | 67.63 µs | +14.1% | 2 runs | 65.35 µs → 69.91 µs |
| `tui/review/hard_link_accounting` | 2.746 ms | 2.345 ms | +17.1% | **Check slowdown** | 2.314 ms → 2.376 ms |
| `tui/review/list_failure_and_recovery` | 14.28 µs | 12.08 µs | +18.2% | **Check slowdown** | 12.11 µs → 12.04 µs |
| `tui/review/open_existing_scan_end_to_end` | 10.45 ms | 8.707 ms | +20.1% | **Check slowdown** | 8.625 ms → 8.789 ms |
| `tui/review/planner_only` | 10.65 ms | 8.837 ms | +20.5% | **Check slowdown** | 8.889 ms → 8.785 ms |
| `tui/review/prepare_and_publish` | 11.06 ms | 9.009 ms | +22.8% | **Check slowdown** | 9.108 ms → 8.911 ms |
| `tui/review/rescan_invalidation` | 2.97 µs | 2.506 µs | +18.5% | **Check slowdown** | 2.485 µs → 2.527 µs |
| `tui/review/resize_open_details` | 17.34 µs | 14.43 µs | +20.2% | **Check slowdown** | 14.01 µs → 14.85 µs |
| `tui/review/same_list_refresh` | 13.96 µs | 11.85 µs | +17.8% | **Check slowdown** | 11.75 µs → 11.95 µs |
| `tui/review/toggle_input` | 352 ns | 300.8 ns | +17.0% | **Check slowdown** | 296.3 ns → 305.3 ns |
| `tui/wide100k/cursor_move_and_frame_200x60` | 546.3 µs | 473.4 µs | +15.4% | **Check slowdown** | 466.4 µs → 480.3 µs |
| `tui/wide100k/listing_entries_allocated` | 811.1 µs | 693.2 µs | +17.0% | **Check slowdown** | 686.9 µs → 699.5 µs |
| `tui/wide100k/listing_entries_unique` | 805.2 µs | 691.4 µs | +16.5% | **Check slowdown** | 695.3 µs → 687.4 µs |
| `tui/wide100k/listing_kind_allocated` | 5.758 ms | 4.828 ms | +19.3% | **Check slowdown** | 4.834 ms → 4.821 ms |
| `tui/wide100k/listing_kind_unique` | 5.712 ms | 4.841 ms | +18.0% | **Check slowdown** | 4.715 ms → 4.967 ms |
| `tui/wide100k/listing_modified_allocated` | 2.842 ms | 2.485 ms | +14.3% | 2 runs | 2.414 ms → 2.557 ms |
| `tui/wide100k/listing_modified_unique` | 2.885 ms | 2.479 ms | +16.4% | **Check slowdown** | 2.456 ms → 2.502 ms |
| `tui/wide100k/listing_name_allocated` | 771.5 µs | 684.5 µs | +12.7% | 2 runs | 667.1 µs → 701.8 µs |
| `tui/wide100k/listing_name_unique` | 760.8 µs | 680.4 µs | +11.8% | 2 runs | 656.9 µs → 703.9 µs |
| `tui/wide100k/listing_size_allocated` | 2.615 ms | 2.223 ms | +17.7% | **Check slowdown** | 2.193 ms → 2.253 ms |
| `tui/wide100k/listing_size_unique` | 2.583 ms | 2.234 ms | +15.6% | **Check slowdown** | 2.21 ms → 2.258 ms |
| `tui/wide100k/local_filter_keystroke` | 5.207 ms | 4.386 ms | +18.7% | **Check slowdown** | 4.33 ms → 4.443 ms |
| `tui/wide100k/open_dir` | 2.601 ms | 2.254 ms | +15.4% | **Check slowdown** | 2.252 ms → 2.255 ms |
