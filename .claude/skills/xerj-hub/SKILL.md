---
name: xerj-hub
description: Answer a question about public source code, a standard, a regulation or an advisory feed from a pre-indexed hub corpus with one command, xerj "your question". Use it for exact public material you cannot quote from memory. Not for this project's own files.
---
<!-- xerj-init-version: 14 sha256:7d3e21b11623d6d4 -->

# XERJ hub: ask, do not clone

- **HUB**: public material you cannot quote exactly (a library's source at a pinned commit, a
  standard, a regulation, an advisory feed): `xerj "<question>"`.
- **LOCAL**: files only this machine has: `xerj autoindex <folder> --prefix <name>` once, then
  `xerj search` / `xerj def` with that `--prefix <name>` (without it: the default `ax` prefix).
- **NEITHER**: a fact you can already state exactly. Retrieval on memorised content only adds cost.

```sh
xerj "<question>"          # one word: xerj ask "<word>"
xerj ask --def <SYMBOL>    # a value, a signature or a default; --corpus <slug> if ambiguous
```

No corpus name, no clone, no index: XERJ picks the corpus, fetches its signed pack on first use and
answers. Retrieval is lexical: use the words and identifiers the source uses. A good answer:

```text
<corpus>  pin <date> (<N> days old)  <licence>  <file>:<line>
<the passage, or the declaration>
answered from: local pack
```

`answered from:` can also say `hosted hub`. Tell the user the corpus, pin date and licence the
answer rests on. `warning: approach-only licence` means read the source, do not copy it.

When it does not answer:

- Exit 4: several corpora fit; they print one per line. Run again with `--corpus <slug>`.
- Exit 1: the hub does not hold it, or covers the topic only weakly. Say so; do not answer from
  memory or pick a nearest corpus. `xerj hub find` lists what the hub has.
- Exit 3: a pack failed its checksum or signature check and was discarded. Tell the user.
- Exit 5: this build has no hub public key. Tell the user; a retry will not help.
- `run: xerj hub pull <slug> (<MB> MB)`: the pack is above the automatic download limit. Run that
  line, then ask again.

The node: XERJ uses the one on `--url`, `$XERJ_URL` or `localhost:9200`, else starts its own.
Stop only the node you started: `xerj hub stop`, or the PID you recorded.
Never `pkill xerj` or `killall xerj`: other XERJ nodes may be running on this machine.

By default, inside a git repository the question is answered on this machine. Outside one it may be
sent to the hosted hub. `xerj hub config hosted off` forbids that.

MCP: `xerj_hub_ask` `{question, corpus?}`, `xerj_hub_def` `{slug, symbol}`, `xerj_hub_find`
`{question}` run the same flow. A hub tool answers only from packs already on this machine; it
never downloads one (it prints the `xerj hub pull <slug>` line) and reads only the cached
catalogue: if none is cached, run `xerj hub sync` in a shell once.
