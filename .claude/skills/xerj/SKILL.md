---
name: xerj
description: Start project code, SQL, spec, and doc lookups with XERJ rather than raw grep/glob. MCP `xerj_search` (shell `xerj search`) returns ranked passages with path and line, `xerj_def` (`xerj def`) symbol definitions, and `xerj rg` bounded source-first grep.
---
<!-- xerj-init-version: 14 sha256:579cacd0a5df9177 -->

# XERJ: local code search

Start lookups with XERJ rather than raw `grep`/`glob` (which floods context with logs and bundles). MCP tools first; shell equivalents in parentheses when `xerj_*` tools are hidden or unavailable:

- `xerj_search` `{query, prefix?}` (`xerj search "<2-4 keywords>"`): ranked passages in LEANE wire by default (`ok path:line : kind` + 1-space verbatim lines, `in <dir>/` prefix factoring). Pass `format: "leane"` (CLI `--leane`) for locators only, or `--text` for legacy prose.
- `xerj_def` `{symbol, prefix?}` (`xerj def <symbol>`): where a symbol is defined in LEANE wire (`path:line` and verbatim declaration; `--leane` for locators only).
- Bounded regex/literal fallback: `xerj rg <pattern> .`.

The ranking matches words, not meaning: use words the code would use. A passage is the actual code at that path; cite its `path:line`.

- Index once: `xerj autoindex <folder> --prefix <name>` (a re-run is incremental). Pass it as `prefix` (shell: the same `--prefix <name>`); else the default `ax` prefix.
- A stale-index note, or a miss on code written after indexing: run the autoindex line again.
- Find an installed skill by task: `xerj autoindex --skills` once, then `xerj search --prefix skills "<what you want to do>"`.
