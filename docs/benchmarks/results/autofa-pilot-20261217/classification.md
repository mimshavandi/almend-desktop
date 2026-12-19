# AutoFA taxonomy classification against the hand-made mechanism labels

## qwen3-8b: 41 classified, 2 not

- 21 × TOOL-RF (accept)
- 19 × no_supported_failure (review)
- 1 × TOOL-MA (accept)

## llama31-8b: 39 classified, 6 not

- 24 × TOOL-RF (accept)
- 8 × TOOL-MA (accept)
- 2 × OWN-IF (accept)
- 2 × no_supported_failure (review)
- 1 × OWN-SAT (accept)
- 1 × TOOL-TH (accept)
- 1 × TOOL-FN (accept)

## llama3b: 25 classified, 20 not

- 14 × TOOL-TH (accept)
- 7 × TOOL-RF (accept)
- 3 × TOOL-MA (accept)
- 1 × OWN-IF (accept)

## Known mechanism (rows) against AutoFA's code (columns), failed runs that were classified

| mechanism | OWN-IF | OWN-SAT | TOOL-FN | TOOL-MA | TOOL-RF | TOOL-TH | no_supported_failure |
|---|---|---|---|---|---|---|---|
| extra_or_conflicting_fields | 0 | 0 | 0 | 8 | 48 | 0 | 1 |
| guide_name_is_a_tool_name | 0 | 1 | 0 | 2 | 3 | 14 | 0 |
| missing_fields | 0 | 0 | 1 | 6 | 8 | 0 | 9 |
| no_known_mechanism | 3 | 0 | 0 | 0 | 0 | 0 | 11 |
| retry_loop_to_stop | 0 | 0 | 0 | 7 | 45 | 15 | 0 |
| unknown_guide_name | 0 | 1 | 0 | 2 | 3 | 15 | 0 |
| wrong_artifact_id | 0 | 0 | 0 | 1 | 1 | 0 | 0 |
