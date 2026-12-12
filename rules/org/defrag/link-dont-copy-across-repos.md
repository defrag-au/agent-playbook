---
id: defrag-link-dont-copy-across-repos
title: Link another repository's data from a doc; do not copy it
layer: org
activation: ecosystem:defrag
priority: 55
overrides:
targets:
---

## Directive

A doc describing data that another repository owns, or a page generated from it, → **link to it,
do not copy it in.** Keep only what the doc itself owns.

- **Link the source and its readable form.** The source is the file on GitHub
  (`https://github.com/defrag-au/<repo>/blob/main/<path>`). The readable form is the generated or
  published page, usually a `docs.augmint.bot` book page. Put the sibling-checkout path beside a
  published link, as `docs-and-strategy/books/<book>/<page>.md`, for readers working offline or
  behind Cloudflare Access.
- **Keep the content the doc owns.** That is writers' readings, decisions and their history, and
  rationale. A table that mixes owned columns with copied ones becomes a table of the owned
  columns, keyed by the stable identifier (a name or code), with the copied columns replaced by
  the link.
- **Say how the pin relates.** If the repository consumes the data by git rev, say so: the
  published page can run ahead of what this repository builds until the pin moves.
- **No copied counts.** "The lexicon stands at 2,298 roots" is stale by the next data edit. Link
  to where the current number is generated.

Before writing a cross-repo doc path, find which repository owns the file now. After a crate
moves, sweep the old path with `at-peek` across every doc that referenced it.

## Rationale

Incident, 2026-12-12: Perpish moved from `hodlcroft/compositor` to `defrag-au/partners`, and on
the same day its role table was revised. Sixteen roles replaced fifteen, Reject went from 10 to
14, eight names were restored and Herald was added. Three hand-copied tables were already behind
the data: compositor's `docs/perps-canon.md` §5, the crate README, and the Perpish book's
generated reference (stale only until it was regenerated). The canon doc also copied the unfiled
share (1%, now 2%) and the lexicon's root count. The user's correction: *the canon doc should use
some kind of cross repo link for the docs rather than embedding.* §5 now links `roles.psv` and the
book's generated role reference, and keeps only the "In the world" readings it owns.

A copied table is a second source of truth with no `--check` behind it. The generated reference
has one (`perpish_dictionary --check`), so it is the one to point at.

## Applies to

Docs and READMEs. Code still consumes data through its dependency, never through a link. A
snapshot taken deliberately, such as a decision record quoting the figures that were decided, is
history and stays.
