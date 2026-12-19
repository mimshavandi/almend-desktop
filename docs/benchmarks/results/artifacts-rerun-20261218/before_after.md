# Artifact pilot, before and after

## qwen3-8b (same 20 rounds, 10 tasks each)

- before: 157/200 (78%, 72.3–83.6)
- after: 178/200 (89%, 83.9–92.6)

| task | before | after |
|---|---|---|
| bar-chart | 20/20 | 20/20 |
| edit-existing | 20/20 | 20/20 |
| markdown-note | 20/20 | 20/20 |
| needs-the-guide | 0/20 | 0/20 |
| pomodoro-timer | 17/20 | 19/20 |
| quiz | 20/20 | 19/20 |
| rewrite | 0/20 | 20/20 |
| tip-calculator | 20/20 | 20/20 |
| todo-list | 20/20 | 20/20 |
| unit-converter | 20/20 | 20/20 |

| stop | before | after |
|---|---|---|
| completed | 180 | 199 |
| length | 0 | 1 |
| repeated_call | 16 | 0 |
| tool_errors | 4 | 0 |

| mechanism (runs showing it) | before | after |
|---|---|---|
| missing_fields | 54 | 0 |
| extra_or_conflicting_fields | 39 | 22 |
| tool_name_as_title | 0 | 0 |
| guide_name_is_a_tool_name | 0 | 0 |
| unknown_guide_name | 0 | 0 |
| wrong_artifact_id | 0 | 0 |
| retry_loop_to_stop | 20 | 0 |

After, per run: median 6458 tokens (in+out), median wall time 14.1 s, median 2 steps. Before: not recorded.

## llama31-8b (same 20 rounds, 10 tasks each)

- before: 76/200 (38%, 31.6–44.9)
- after: 100/200 (50%, 43.1–56.9)

| task | before | after |
|---|---|---|
| bar-chart | 6/20 | 8/20 |
| edit-existing | 20/20 | 20/20 |
| markdown-note | 9/20 | 7/20 |
| needs-the-guide | 0/20 | 0/20 |
| pomodoro-timer | 10/20 | 17/20 |
| quiz | 6/20 | 3/20 |
| rewrite | 0/20 | 13/20 |
| tip-calculator | 10/20 | 13/20 |
| todo-list | 7/20 | 15/20 |
| unit-converter | 8/20 | 4/20 |

| stop | before | after |
|---|---|---|
| completed | 100 | 130 |
| length | 2 | 4 |
| repeated_call | 16 | 4 |
| step_limit | 17 | 35 |
| tool_errors | 65 | 27 |

| mechanism (runs showing it) | before | after |
|---|---|---|
| missing_fields | 49 | 0 |
| extra_or_conflicting_fields | 106 | 122 |
| tool_name_as_title | 0 | 0 |
| guide_name_is_a_tool_name | 8 | 0 |
| unknown_guide_name | 10 | 9 |
| wrong_artifact_id | 5 | 0 |
| retry_loop_to_stop | 81 | 31 |

After, per run: median 11656 tokens (in+out), median wall time 21.0 s, median 3 steps. Before: not recorded.

## llama3b (same 10 rounds, 10 tasks each)

- before: 1/100 (1%, 0.2–5.4)
- after: 2/100 (2%, 0.6–7.0)
- after, all 200 runs: 4/200 (2%, 0.8–5.0)

| task | before | after |
|---|---|---|
| bar-chart | 0/10 | 0/10 |
| edit-existing | 1/10 | 1/10 |
| markdown-note | 0/10 | 1/10 |
| needs-the-guide | 0/10 | 0/10 |
| pomodoro-timer | 0/10 | 0/10 |
| quiz | 0/10 | 0/10 |
| rewrite | 0/10 | 0/10 |
| tip-calculator | 0/10 | 0/10 |
| todo-list | 0/10 | 0/10 |
| unit-converter | 0/10 | 0/10 |

| stop | before | after |
|---|---|---|
| completed | 4 | 3 |
| length | 1 | 8 |
| repeated_call | 63 | 21 |
| step_limit | 0 | 43 |
| tool_errors | 32 | 25 |

| mechanism (runs showing it) | before | after |
|---|---|---|
| missing_fields | 5 | 0 |
| extra_or_conflicting_fields | 17 | 83 |
| tool_name_as_title | 1 | 0 |
| guide_name_is_a_tool_name | 78 | 0 |
| unknown_guide_name | 81 | 25 |
| wrong_artifact_id | 1 | 0 |
| retry_loop_to_stop | 95 | 46 |

After, per run: median 26948 tokens (in+out), median wall time 14.3 s, median 8 steps. Before: not recorded.

