## Sweep performance · Linux x86_64

`55759db3658d` · 2027-01-01T15:27:15+00:00 · Intel(R) Xeon(R) 6975P-C (4 CPUs) · rustc 1.100.1 (20ddd0171 2026-11-25)

171 measured, 171 compared, **4 possible slowdowns**. Build and discovery took 130.94 s, measurements took 251.35 s.

Recent matching main runs (oldest first) — `834da30fa6e4` (2026-12-28), `55759db3658d` (2026-12-31)

### Review these changes

- classify/400k/analysis +17.3% (34.85 ms → 40.87 ms)
- tui/1m/global_search_name +19.6% (13.8 ms → 16.5 ms)
- tui/1m/largest_files_45mb +17.7% (11.57 ms → 13.62 ms)
- tui/1m/rescan/path_only_carry_100k +46.6% (30.21 ms → 44.29 ms)

Lower is faster. Review increases of at least 15% that clear the uncertainty and historical variability checks. Timing is advisory.

| Benchmark | Median | Reference | Change | Evidence | Prior medians, oldest first |
|---|---:|---:|---:|---|---|
| `classify/100k/analysis` | 8.757 ms | 8.703 ms | +0.6% | 1 run | — → 8.703 ms |
| `classify/100k/cancel_before_start` | 20.89 µs | 20.26 µs | +3.1% | 1 run | — → 20.26 µs |
| `classify/100k/classify` | 2.515 ms | 2.492 ms | +1.0% | 1 run | — → 2.492 ms |
| `classify/100k/contributors_inferred` | 9.298 µs | 9.31 µs | -0.1% | 1 run | — → 9.31 µs |
| `classify/100k/effective_lookup_x1000` | 79.39 µs | 78.53 µs | +1.1% | 1 run | — → 78.53 µs |
| `classify/100k/grouped_report` | 2.126 µs | 2.126 µs | -0.0% | 1 run | — → 2.126 µs |
| `classify/100k/grouped_report_filtered` | 2.468 µs | 2.48 µs | -0.5% | 1 run | — → 2.48 µs |
| `classify/100k/summary` | 2.835 ms | 2.785 ms | +1.8% | 1 run | — → 2.785 ms |
| `classify/400k/analysis` | 40.87 ms | 34.85 ms | +17.3% | **Check slowdown** | — → 34.85 ms |
| `classify/400k/cancel_before_start` | 21.14 µs | 20.28 µs | +4.2% | 1 run | — → 20.28 µs |
| `classify/400k/classify` | 9.116 ms | 8.513 ms | +7.1% | 1 run | — → 8.513 ms |
| `classify/400k/contributors_inferred` | 29.61 µs | 29.44 µs | +0.6% | 1 run | — → 29.44 µs |
| `classify/400k/effective_lookup_x1000` | 120.7 µs | 118.7 µs | +1.6% | 1 run | — → 118.7 µs |
| `classify/400k/grouped_report` | 5.908 µs | 5.939 µs | -0.5% | 1 run | — → 5.939 µs |
| `classify/400k/grouped_report_filtered` | 6.984 µs | 6.987 µs | -0.0% | 1 run | — → 6.987 µs |
| `classify/400k/summary` | 13.79 ms | 13.05 ms | +5.7% | 1 run | — → 13.05 ms |
| `classify/800k/analysis` | 88.39 ms | 78.09 ms | +13.2% | 1 run | — → 78.09 ms |
| `classify/800k/cancel_before_start` | 20.72 µs | 20.2 µs | +2.6% | 1 run | — → 20.2 µs |
| `classify/800k/classify` | 19.55 ms | 18.33 ms | +6.7% | 1 run | — → 18.33 ms |
| `classify/800k/contributors_inferred` | 115.3 µs | 153.3 µs | -24.8% | 1 run | — → 153.3 µs |
| `classify/800k/effective_lookup_x1000` | 136.3 µs | 135.6 µs | +0.5% | 1 run | — → 135.6 µs |
| `classify/800k/grouped_report` | 19.03 µs | 18.87 µs | +0.8% | 1 run | — → 18.87 µs |
| `classify/800k/grouped_report_filtered` | 22.71 µs | 22.64 µs | +0.3% | 1 run | — → 22.64 µs |
| `classify/800k/summary` | 30.95 ms | 29.84 ms | +3.7% | 1 run | — → 29.84 ms |
| `classify/explorer/artifacts_regroup` | 19.11 µs | 19.15 µs | -0.2% | 1 run | — → 19.15 µs |
| `classify/explorer/artifacts_unclassified_toggle` | 9.743 µs | 9.822 µs | -0.8% | 1 run | — → 9.822 µs |
| `classify/explorer/artifacts_view_frame_200x60` | 149 µs | 148.7 µs | +0.2% | 1 run | — → 148.7 µs |
| `classify/explorer/explorer_frame_with_labels_200x60` | 191.1 µs | 192.9 µs | -0.9% | 1 run | — → 192.9 µs |
| `classify/explorer/listing_ecosystem_filter` | 697.2 µs | 684.8 µs | +1.8% | 1 run | — → 684.8 µs |
| `classify/explorer/listing_no_label_filter` | 80.86 µs | 79.39 µs | +1.9% | 1 run | — → 79.39 µs |
| `classify/explorer/listing_unclassified_filter` | 678 µs | 673.4 µs | +0.7% | 1 run | — → 673.4 µs |
| `classify/locations/broad_home` | 351.6 µs | 351.1 µs | +0.1% | 1 run | — → 351.1 µs |
| `classify/locations/narrow_dir_root` | 30.51 µs | 30.5 µs | +0.0% | 1 run | — → 30.5 µs |
| `classify/locations/narrow_file_root` | 30.4 µs | 30.46 µs | -0.2% | 1 run | — → 30.46 µs |
| `classify/locations/overlapping_roots` | 1.192 ms | 1.19 ms | +0.1% | 1 run | — → 1.19 ms |
| `classify/locations/wildcard_var_folders` | 1.637 ms | 1.625 ms | +0.8% | 1 run | — → 1.625 ms |
| `classify/nested/analysis` | 33.95 ms | 32.49 ms | +4.5% | 1 run | — → 32.49 ms |
| `classify/nested/classify` | 4.201 ms | 4.229 ms | -0.7% | 1 run | — → 4.229 ms |
| `classify/nested/contributors_inferred` | 282.6 µs | 316.3 µs | -10.7% | 1 run | — → 316.3 µs |
| `classify/nested/grouped_report_filtered_by_confidence` | 319.8 µs | 322.6 µs | -0.9% | 1 run | — → 322.6 µs |
| `classify/nested/grouped_report_filtered_by_ecosystem` | 323.6 µs | 325.6 µs | -0.6% | 1 run | — → 325.6 µs |
| `classify/nested/grouped_report_filtered_by_kind` | 224.7 µs | 226.6 µs | -0.8% | 1 run | — → 226.6 µs |
| `classify/nested/grouped_report_filtered_by_location` | 253.7 µs | 256.9 µs | -1.2% | 1 run | — → 256.9 µs |
| `classify/nested/summary` | 16.88 ms | 15.98 ms | +5.6% | 1 run | — → 15.98 ms |
| `classify/wide/child_tags` | 38.84 µs | 38.94 µs | -0.3% | 1 run | — → 38.94 µs |
| `classify/wide/classify` | 295.6 µs | 296 µs | -0.1% | 1 run | — → 296 µs |
| `engine/workers/1` | 7.695 ms | 7.725 ms | -0.4% | 2 runs | 7.985 ms → 7.465 ms |
| `engine/workers/16` | 9.236 ms | 8.629 ms | +7.0% | 2 runs | 8.566 ms → 8.693 ms |
| `engine/workers/4` | 8.883 ms | 7.869 ms | +12.9% | 2 runs | 7.721 ms → 8.017 ms |
| `finalize/files_top50` | 2.73 ms | 2.891 ms | -5.6% | 2 runs | 2.974 ms → 2.808 ms |
| `finalize/finish` | 2.402 ms | 2.458 ms | -2.3% | 2 runs | 2.438 ms → 2.478 ms |
| `finalize/finish_with_mounts` | 2.461 ms | 2.513 ms | -2.1% | 2 runs | 2.502 ms → 2.523 ms |
| `finalize/report_depth2_json` | 57.44 µs | 56.73 µs | +1.2% | 2 runs | 56.95 µs → 56.51 µs |
| `overlapping_roots/nested` | 4.41 ms | 4.135 ms | +6.6% | 2 runs | 4.192 ms → 4.078 ms |
| `overlapping_roots/single` | 4.331 ms | 4.077 ms | +6.2% | 2 runs | 4.213 ms → 3.941 ms |
| `plan/aliases/build` | 137.8 µs | 136.7 µs | +0.8% | 2 runs | 137 µs → 136.5 µs |
| `plan/competing/build` | 4.147 ms | 4.137 ms | +0.2% | 2 runs | 4.156 ms → 4.119 ms |
| `plan/hard_links/build` | 5.466 ms | 5.378 ms | +1.6% | 2 runs | 5.315 ms → 5.441 ms |
| `plan/hard_links/interrupt` | 3.064 ms | 2.97 ms | +3.1% | 2 runs | 2.89 ms → 3.051 ms |
| `plan/hard_links/json` | 76.07 µs | 71.58 µs | +6.3% | 2 runs | 69.85 µs → 73.31 µs |
| `plan/hard_links/report` | 1.39 ms | 1.396 ms | -0.4% | 2 runs | 1.402 ms → 1.389 ms |
| `plan/hard_links/select_all_clear` | 246.5 ns | 256.2 ns | -3.8% | 2 runs | 248.1 ns → 264.4 ns |
| `plan/hard_links/selection_totals` | 1.356 ms | 1.365 ms | -0.7% | 2 runs | 1.369 ms → 1.362 ms |
| `plan/hard_links/text` | 31.57 µs | 31.54 µs | +0.1% | 2 runs | 31.63 µs → 31.45 µs |
| `plan/home_diagnostics/build` | 2.086 ms | 2.052 ms | +1.6% | 2 runs | 2.07 ms → 2.034 ms |
| `plan/home_diagnostics/full_json` | 4.201 ms | 4.102 ms | +2.4% | 2 runs | 3.994 ms → 4.21 ms |
| `plan/home_diagnostics/full_report` | 2.276 ms | 2.306 ms | -1.3% | 2 runs | 2.338 ms → 2.273 ms |
| `plan/home_diagnostics/limited_json` | 46.86 µs | 44.5 µs | +5.3% | 2 runs | 42.74 µs → 46.27 µs |
| `plan/home_diagnostics/limited_report` | 37.49 µs | 37.67 µs | -0.5% | 2 runs | 37.6 µs → 37.74 µs |
| `plan/home_diagnostics/limited_text` | 20.19 µs | 20.28 µs | -0.4% | 2 runs | 20.17 µs → 20.39 µs |
| `plan/nested_units/build` | 48.79 µs | 49.13 µs | -0.7% | 2 runs | 49.6 µs → 48.65 µs |
| `plan/no_candidates/build` | 4.881 µs | 5.083 µs | -4.0% | 2 runs | 5.191 µs → 4.975 µs |
| `plan/workspace/build` | 787.7 µs | 774.1 µs | +1.8% | 2 runs | 758.1 µs → 790.1 µs |
| `plan/workspace/interrupt` | 553 µs | 545.3 µs | +1.4% | 2 runs | 541.4 µs → 549.3 µs |
| `plan/workspace/json` | 718.9 µs | 700.3 µs | +2.7% | 2 runs | 686.1 µs → 714.6 µs |
| `plan/workspace/report` | 214.6 µs | 208.4 µs | +3.0% | 2 runs | 209.8 µs → 207 µs |
| `plan/workspace/select_all_clear` | 2.316 µs | 2.3 µs | +0.7% | 2 runs | 2.309 µs → 2.291 µs |
| `plan/workspace/selection_totals` | 1.852 µs | 1.855 µs | -0.1% | 2 runs | 1.851 µs → 1.858 µs |
| `plan/workspace/text` | 299.7 µs | 296.6 µs | +1.1% | 2 runs | 295.3 µs → 297.9 µs |
| `policy/100k/assess_artifacts` | 192.3 µs | 192.2 µs | +0.0% | 2 runs | 191.7 µs → 192.7 µs |
| `policy/100k/assess_point_x1000` | 794 µs | 802.8 µs | -1.1% | 2 runs | 809.7 µs → 795.9 µs |
| `policy/100k/assessor_new` | 61.75 µs | 61.86 µs | -0.2% | 2 runs | 61.91 µs → 61.81 µs |
| `policy/400k/assess_artifacts` | 531.2 µs | 531 µs | +0.0% | 2 runs | 531.4 µs → 530.7 µs |
| `policy/400k/assess_point_x1000` | 1.78 ms | 1.804 ms | -1.3% | 2 runs | 1.828 ms → 1.779 ms |
| `policy/400k/assessor_new` | 176.1 µs | 176.4 µs | -0.2% | 2 runs | 176.4 µs → 176.5 µs |
| `policy/800k/assess_artifacts` | 1.892 ms | 1.899 ms | -0.4% | 2 runs | 1.905 ms → 1.893 ms |
| `policy/800k/assess_point_x1000` | 2.876 ms | 2.931 ms | -1.9% | 2 runs | 2.971 ms → 2.89 ms |
| `policy/800k/assessor_new` | 621.7 µs | 627.8 µs | -1.0% | 2 runs | 628.9 µs → 626.7 µs |
| `policy/alias_roots/assess_points_x1` | 3.38 µs | 3.347 µs | +1.0% | 2 runs | 3.358 µs → 3.336 µs |
| `policy/alias_roots/assessor_new` | 64.95 µs | 64.89 µs | +0.1% | 2 runs | 65.66 µs → 64.12 µs |
| `policy/boundaries/assess_points_x100` | 7.448 ms | 6.963 ms | +7.0% | 2 runs | 6.697 ms → 7.228 ms |
| `policy/boundaries/assessor_new` | 1.038 ms | 1.05 ms | -1.1% | 2 runs | 1.041 ms → 1.059 ms |
| `policy/collection_members/assess_points_x100` | 47.31 µs | 48.14 µs | -1.7% | 2 runs | 49.14 µs → 47.14 µs |
| `policy/collection_members/assessor_new` | 621.2 ns | 630.1 ns | -1.4% | 2 runs | 635.1 ns → 625.2 ns |
| `policy/deep_nesting/assess_points_x1` | 5.385 µs | 5.389 µs | -0.1% | 2 runs | 5.381 µs → 5.396 µs |
| `policy/deep_nesting/assessor_new` | 22.74 µs | 22.51 µs | +1.0% | 2 runs | 22.34 µs → 22.68 µs |
| `policy/interactive/browse_1000_x10` | 1.538 ms | 1.538 ms | +0.0% | 2 runs | 1.539 ms → 1.537 ms |
| `policy/many_labels/assess_points_x1` | 870.7 µs | 974.3 µs | -10.6% | 2 runs | 851.7 µs → 1.097 ms |
| `policy/many_labels/assessor_new` | 4.873 ms | 4.866 ms | +0.1% | 2 runs | 4.849 ms → 4.883 ms |
| `policy/multi_attach/assess_points_x1` | 14.9 µs | 14.87 µs | +0.2% | 2 runs | 14.84 µs → 14.9 µs |
| `policy/multi_attach/assessor_new` | 206.9 µs | 201.4 µs | +2.7% | 2 runs | 202.3 µs → 200.6 µs |
| `policy/nested_roots/assess_points_x1` | 3.327 µs | 3.346 µs | -0.6% | 2 runs | 3.38 µs → 3.312 µs |
| `policy/nested_roots/assessor_new` | 38.46 µs | 39.11 µs | -1.7% | 2 runs | 38.87 µs → 39.36 µs |
| `policy/nested_worktrees/assess_top` | 384 ns | 378.6 ns | +1.4% | 2 runs | 378.1 ns → 379.1 ns |
| `policy/nested_worktrees/assessor_new` | 12.34 ms | 12.21 ms | +1.1% | 2 runs | 12.13 ms → 12.28 ms |
| `policy/registry_build` | 4.867 µs | 5.222 µs | -6.8% | 2 runs | 5.493 µs → 4.952 µs |
| `render_depth2/json` | 56.38 µs | 56.26 µs | +0.2% | 2 runs | 56.89 µs → 55.62 µs |
| `render_depth2/text` | 93.6 µs | 92.1 µs | +1.6% | 2 runs | 89.75 µs → 94.45 µs |
| `tui/100k/cursor_move_and_frame_200x60` | 279.7 µs | 279.4 µs | +0.1% | 1 run | — → 279.4 µs |
| `tui/100k/details_scroll_and_frame_200x60` | 311 µs | 313.6 µs | -0.8% | 1 run | — → 313.6 µs |
| `tui/100k/enter_and_leave` | 639.1 ns | 637.8 ns | +0.2% | 1 run | — → 637.8 ns |
| `tui/100k/global_search_name` | 1.264 ms | 1.285 ms | -1.6% | 1 run | — → 1.285 ms |
| `tui/100k/global_search_path` | 2.304 ms | 2.304 ms | +0.0% | 1 run | — → 2.304 ms |
| `tui/100k/largest_files_45mb` | 1.024 ms | 1.04 ms | -1.5% | 1 run | — → 1.04 ms |
| `tui/100k/rescan/capture_and_reconcile_100k` | 18.18 ms | 17.74 ms | +2.5% | 1 run | — → 17.74 ms |
| `tui/100k/rescan/capture_and_reconcile_10k` | 2.263 ms | 2.33 ms | -2.9% | 1 run | — → 2.33 ms |
| `tui/100k/rescan/path_only_carry_100k` | 18.38 ms | 19.29 ms | -4.7% | 1 run | — → 19.29 ms |
| `tui/100k/rescan/path_only_carry_10k` | 2.079 ms | 2.262 ms | -8.1% | 1 run | — → 2.262 ms |
| `tui/100k/select_toggle_sync_totals` | 360.3 ns | 356.9 ns | +1.0% | 1 run | — → 356.9 ns |
| `tui/100k/selection_local_unique_everything` | 3.205 ms | 3.205 ms | -0.0% | 1 run | — → 3.205 ms |
| `tui/1m/cursor_move_and_frame_200x60` | 543.2 µs | 545.4 µs | -0.4% | 1 run | — → 545.4 µs |
| `tui/1m/details_scroll_and_frame_200x60` | 526.8 µs | 529.7 µs | -0.5% | 1 run | — → 529.7 µs |
| `tui/1m/enter_and_leave` | 3.42 µs | 3.402 µs | +0.5% | 1 run | — → 3.402 µs |
| `tui/1m/global_search_name` | 16.5 ms | 13.8 ms | +19.6% | **Check slowdown** | — → 13.8 ms |
| `tui/1m/global_search_path` | 28.62 ms | 28.17 ms | +1.6% | 1 run | — → 28.17 ms |
| `tui/1m/largest_files_45mb` | 13.62 ms | 11.57 ms | +17.7% | **Check slowdown** | — → 11.57 ms |
| `tui/1m/rescan/capture_and_reconcile_100k` | 44.54 ms | 39.1 ms | +13.9% | 1 run | — → 39.1 ms |
| `tui/1m/rescan/capture_and_reconcile_10k` | 4.437 ms | 4.538 ms | -2.2% | 1 run | — → 4.538 ms |
| `tui/1m/rescan/path_only_carry_100k` | 44.29 ms | 30.21 ms | +46.6% | **Check slowdown** | — → 30.21 ms |
| `tui/1m/rescan/path_only_carry_10k` | 4.537 ms | 4.714 ms | -3.7% | 1 run | — → 4.714 ms |
| `tui/1m/select_toggle_sync_totals` | 360.6 ns | 359.3 ns | +0.4% | 1 run | — → 359.3 ns |
| `tui/1m/selection_local_unique_everything` | 52.83 ms | 51.96 ms | +1.7% | 1 run | — → 51.96 ms |
| `tui/500k/cursor_move_and_frame_200x60` | 538 µs | 537.7 µs | +0.1% | 1 run | — → 537.7 µs |
| `tui/500k/details_scroll_and_frame_200x60` | 523 µs | 525.1 µs | -0.4% | 1 run | — → 525.1 µs |
| `tui/500k/enter_and_leave` | 2.103 µs | 2.065 µs | +1.8% | 1 run | — → 2.065 µs |
| `tui/500k/global_search_name` | 5.188 ms | 5.252 ms | -1.2% | 1 run | — → 5.252 ms |
| `tui/500k/global_search_path` | 13.57 ms | 13.08 ms | +3.7% | 1 run | — → 13.08 ms |
| `tui/500k/largest_files_45mb` | 6.116 ms | 5.527 ms | +10.7% | 1 run | — → 5.527 ms |
| `tui/500k/rescan/capture_and_reconcile_100k` | 29.37 ms | 28.61 ms | +2.6% | 1 run | — → 28.61 ms |
| `tui/500k/rescan/capture_and_reconcile_10k` | 3.507 ms | 3.673 ms | -4.5% | 1 run | — → 3.673 ms |
| `tui/500k/rescan/path_only_carry_100k` | 27.18 ms | 27.84 ms | -2.4% | 1 run | — → 27.84 ms |
| `tui/500k/rescan/path_only_carry_10k` | 3.15 ms | 3.411 ms | -7.6% | 1 run | — → 3.411 ms |
| `tui/500k/select_toggle_sync_totals` | 361.5 ns | 360 ns | +0.4% | 1 run | — → 360 ns |
| `tui/500k/selection_local_unique_everything` | 24.21 ms | 23.92 ms | +1.2% | 1 run | — → 23.92 ms |
| `tui/review/add_matching_input` | 21.34 µs | 20.51 µs | +4.1% | 1 run | — → 20.51 µs |
| `tui/review/cached_return` | 115.1 ns | 114.1 ns | +0.9% | 1 run | — → 114.1 ns |
| `tui/review/cursor_and_frame` | 381.6 µs | 379.7 µs | +0.5% | 1 run | — → 379.7 µs |
| `tui/review/diagnostic_page_keys` | 114.5 ns | 113.9 ns | +0.5% | 1 run | — → 113.9 ns |
| `tui/review/filter_diagnostics` | 76.49 µs | 77.27 µs | -1.0% | 1 run | — → 77.27 µs |
| `tui/review/hard_link_accounting` | 3.044 ms | 3.039 ms | +0.2% | 1 run | — → 3.039 ms |
| `tui/review/list_failure_and_recovery` | 15.46 µs | 15.4 µs | +0.4% | 1 run | — → 15.4 µs |
| `tui/review/open_existing_scan_end_to_end` | 11.93 ms | 11.38 ms | +4.8% | 1 run | — → 11.38 ms |
| `tui/review/planner_only` | 11.41 ms | 11.34 ms | +0.7% | 1 run | — → 11.34 ms |
| `tui/review/prepare_and_publish` | 11.58 ms | 11.34 ms | +2.1% | 1 run | — → 11.34 ms |
| `tui/review/rescan_invalidation` | 2.719 µs | 2.677 µs | +1.6% | 1 run | — → 2.677 µs |
| `tui/review/resize_open_details` | 18.93 µs | 18.48 µs | +2.4% | 1 run | — → 18.48 µs |
| `tui/review/same_list_refresh` | 15.28 µs | 15.17 µs | +0.7% | 1 run | — → 15.17 µs |
| `tui/review/toggle_input` | 277.5 ns | 275.8 ns | +0.6% | 1 run | — → 275.8 ns |
| `tui/wide100k/cursor_move_and_frame_200x60` | 567.2 µs | 559.1 µs | +1.5% | 1 run | — → 559.1 µs |
| `tui/wide100k/listing_entries_allocated` | 1.002 ms | 991.1 µs | +1.1% | 1 run | — → 991.1 µs |
| `tui/wide100k/listing_entries_unique` | 1.002 ms | 998.5 µs | +0.4% | 1 run | — → 998.5 µs |
| `tui/wide100k/listing_kind_allocated` | 7.42 ms | 7.435 ms | -0.2% | 1 run | — → 7.435 ms |
| `tui/wide100k/listing_kind_unique` | 7.486 ms | 7.446 ms | +0.5% | 1 run | — → 7.446 ms |
| `tui/wide100k/listing_modified_allocated` | 3.358 ms | 3.362 ms | -0.1% | 1 run | — → 3.362 ms |
| `tui/wide100k/listing_modified_unique` | 3.345 ms | 3.368 ms | -0.7% | 1 run | — → 3.368 ms |
| `tui/wide100k/listing_name_allocated` | 980.9 µs | 964.4 µs | +1.7% | 1 run | — → 964.4 µs |
| `tui/wide100k/listing_name_unique` | 976.2 µs | 965.8 µs | +1.1% | 1 run | — → 965.8 µs |
| `tui/wide100k/listing_size_allocated` | 3.131 ms | 3.124 ms | +0.2% | 1 run | — → 3.124 ms |
| `tui/wide100k/listing_size_unique` | 3.123 ms | 3.118 ms | +0.2% | 1 run | — → 3.118 ms |
| `tui/wide100k/local_filter_keystroke` | 5.677 ms | 5.694 ms | -0.3% | 1 run | — → 5.694 ms |
| `tui/wide100k/open_dir` | 3.075 ms | 3.118 ms | -1.4% | 1 run | — → 3.118 ms |
