# Artifact pilot: summary of the runs

| task | Llama-3.2-3B-Instruct-Q4_K_M | Meta-Llama-3.1-8B-Instruct-Q4_K_M | Qwen3-8B-Q4_K_M |
|---|---|---|---|
| bar-chart | 0/10 | 6/20 | 20/20 |
| edit-existing | 1/10 | 20/20 | 20/20 |
| markdown-note | 0/10 | 9/20 | 20/20 |
| needs-the-guide | 0/10 | 0/20 | 0/20 |
| pomodoro-timer | 0/10 | 10/20 | 17/20 |
| quiz | 0/10 | 6/20 | 20/20 |
| rewrite | 0/10 | 0/20 | 0/20 |
| tip-calculator | 0/10 | 10/20 | 20/20 |
| todo-list | 0/10 | 7/20 | 20/20 |
| unit-converter | 0/10 | 8/20 | 20/20 |
| **all** | **1/100** | **76/200** | **157/200** |

## How the runs ended

| stop | Llama-3.2-3B-Instruct-Q4_K_M | Meta-Llama-3.1-8B-Instruct-Q4_K_M | Qwen3-8B-Q4_K_M |
|---|---|---|---|
| completed | 4 | 100 | 180 |
| length | 1 | 2 | 0 |
| repeated_call | 63 | 16 | 16 |
| step_limit | 0 | 17 | 0 |
| tool_errors | 32 | 65 | 4 |

## Known mechanisms (runs that show each)

| mechanism | Llama-3.2-3B-Instruct-Q4_K_M | Meta-Llama-3.1-8B-Instruct-Q4_K_M | Qwen3-8B-Q4_K_M |
|---|---|---|---|
| missing_fields | 5 | 49 | 54 |
| extra_or_conflicting_fields | 17 | 106 | 39 |
| tool_name_as_title | 1 | 0 | 0 |
| guide_name_is_a_tool_name | 78 | 8 | 0 |
| unknown_guide_name | 81 | 10 | 0 |
| wrong_artifact_id | 1 | 5 | 0 |
| retry_loop_to_stop | 95 | 81 | 20 |
