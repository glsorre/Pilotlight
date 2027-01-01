@AGENTS.md

<!-- xerj:begin (written to CLAUDE.md by `xerj init`; `xerj init --notes --remove` deletes it) -->
## Code search: XERJ

Start lookups with XERJ — raw `grep`/`glob` floods context with logs and bundles, while XERJ returns ranked definitions and bounded `path:line` passages:

- `xerj_search` `{query: "<2-4 keywords>"}`: ranked passages, definitions first.
- `xerj_def` `{symbol}`: definition `path:line` and signature.

No `xerj_*` tools visible? Run via shell (do not fall back to raw `grep`): `xerj search "<2-4 keywords>"`, `xerj def <symbol>`, or `xerj rg <pattern> .`.
Words, not meaning. Index: `xerj autoindex .`. With `--prefix <name>`: pass that name as `prefix` (shell: `--prefix <name>`).
<!-- xerj:end -->
