# Inventory — what came from where

Every rule in this repository exists because something went wrong without it. This file
records the source and the incident, so that a rule's prose can be read as a *conclusion* and
this can be read as the argument for keeping it.

Written 2026-09-21, when the corpus below was consolidated. Nothing has been installed into a
consuming repository yet — see *Not yet done* at the end.

## Sources

| Source | What it was | Destination |
| --- | --- | --- |
| `~/.claude/CLAUDE.md` | Global Claude memory | Split: universal rules → `rules/core/`, Claude quirks → `models/claude-code/` |
| `~/.agents/skills/*` (8 files) | Standing constraints filed as skills | `rules/core/` (5), `rules/rust/` (1), `skills/` (1), superseded (1) |
| `~/.claude/crate-refs/*.md` (2 files) | Crate cheat sheets | `references/crates/` |
| `cnft.dev-workers/CLAUDE.md` | Per-repo notes | `cnft.dev-workers/.playbook/rules/`, `rules/org/defrag/`, `rules/rust/` |
| `cnft.dev-workers/AGENTS.md` | The same notes, plus devshell knowledge | Superseded by the above |
| `shared-crates/CLAUDE.md` | Per-repo notes | `shared-crates/.playbook/rules/`, `rules/org/defrag/`, `rules/rust/` |
| `shared-crates/AGENTS.md` | The same notes, plus devshell knowledge | Superseded by the above |
| `shared-crates/ui/egui-widgets/CLAUDE.md` | Widget library notes | `rules/org/defrag/egui-icons-only`, `references/` |
| `archivist/CLAUDE.md` | Per-repo notes | `archivist/.playbook/rules/` |

## The eight mis-filed skills

All eight carried `description: (no description)` and `disable-model-invocation: true`. A
skill that cannot be described cannot be discovered, and one that cannot be invoked cannot
fire — so none of them was ever loaded by anything. They were rules wearing a skill's file
layout.

The original text of all eight is archived at
[`archive/skills-pre-playbook/`](archive/skills-pre-playbook/README.md), because this file
characterises them and a reader should be able to check. They were retired from
`~/.agents/skills/` on 2026-09-22 — which is not under version control, so the archive is the
only tracked copy of the wording.

| Skill | Went to | Why |
| --- | --- | --- |
| `the-working-first-engineering-rule` | `rules/core/working-first` | Constrains every response |
| `never-make-things-up` | `rules/core/never-make-things-up` | Constrains every response |
| `dont-rush-new-features` | `rules/core/dont-rush-new-features` | Constrains every response |
| `conservative-package-changes` | `rules/core/conservative-package-changes` | Constrains every response |
| `build-often` | `rules/rust/build-often` | Constrains every Rust response |
| `mcp-constraint-rule-ban-serdejsonvalue` | `rules/core/typed-json-only` | Constrains every response |
| `perform-useful-crate-research` | `skills/crate-research` | Genuinely procedural — has a trigger and steps, and now a real `description` |
| `rust-environment-verification` | **Superseded** — see below | |

### `rust-environment-verification` was actively wrong

It said:

> Always verify Rust toolchain availability with `source ~/.bash_profile && cargo --version`
> … Never attempt to install Rust toolchain automatically.

The second sentence is still right and is preserved in `rules/rust/devshell-first`. The first
is now wrong twice over: it picks up an **unpinned** toolchain rather than the devshell's, and
it makes the failure mode depend on whether the shell was warm. It is the exact advice that
`devshell-first` exists to replace.

It is recorded rather than deleted, in
`archivist/.playbook/rules/devshell-commands.md` under "The advice this replaced", because the
symptom it was written for still occurs: in a sandbox, `nix develop` fails with
`Operation not permitted`, which *reads* like a missing environment, and a shell profile is
the first place to look. The correct answer to that symptom is `direnv exec .`, not a profile.

## From `~/.claude/CLAUDE.md`

| Item | Destination |
| --- | --- |
| "Never begin a response with 'Privately,'" | `models/claude-code/addenda/no-privately-preamble` — a harness nudge, not a universal rule |
| Planning stays in thinking | `rules/core/planning-stays-in-thinking` — generalised; the Claude nudge is cited as the worked example |
| Git is the user's domain | `rules/core/git-is-the-users-domain` |
| Edit files with editor tools, never `sed`/`python` | `rules/core/edit-via-editor-tools` — including the incident that motivated it |
| Inline format args | `rules/rust/inline-format-args` |
| Never `serde_json::json!` | `rules/core/typed-json-only` |
| Macroquad / wasm-bindgen runtime pairs | `rules/org/defrag/runtime-pairs` |
| `~/.claude/crate-refs/` pointer | `models/claude-code/addenda/tool-names` + `references/crates/` |
| Black Flag dark-mode rules | **Not migrated** — see below |
| "Check the most recent file in `~/Desktop` for screenshots" | `memory/preferences.md` |

## Conflicts found, and how they were resolved

**1. `cnft.dev-workers` disagreed with itself about the toolchain.** `CLAUDE.md` said lint with
`cargo clippy --fix --allow-dirty --all-targets --all-features -- -D warnings`;
`AGENTS.md` beside it said `nix develop -c cargo clippy …`. Both are read by agents and only
one is correct outside a devshell. Resolved by `rules/rust/devshell-first` (the wrapper) plus
`rules/rust/tooling-handles-grunt-work` (the `--fix` mode) — the two facts were never in
conflict, they were just written into two files that had no way to know about each other.

**2. Rules at the wrong layer.** Several items appeared in a repo file but were true
ecosystem-wide (`patch-blocks`, the widget catalogue, the theme tokens). Applying the layer
test — *is this true of more than one repo?* — moved them up to `rules/org/defrag/`.

**3. Rules at the wrong layer in the other direction.** `d1-write-economics` and
`wasm-safe-serde` came from `cnft.dev-workers` and would have been false positives on
`shared-crates`, which uses neither D1 nor third-party JSON. They were moved down to
`cnft.dev-workers/.playbook/rules/`, each with a note saying when to move them back up.

**4. The override that wasn't needed.** An override was drafted for `archivist`'s devshell
rule, then deleted: `archivist` agrees with `rules/rust/devshell-first` and needs no override,
only an addition. Shipping an override to demonstrate the mechanism would have been a second
copy of a rule that was already correct. No rule in the tree overrides another today.

**5. An org-scoped rule that was really an ecosystem rule.** `defrag-agent-tools` activated on
`org:defrag`, which said *the repositories whose directory is called defrag*. What made it true was
the toolchain: every `defrag-nix` devshell carries the `at-*` binaries, and
`~/code/hodlcroft/compositor` is built with that shell while being operated by hodlcroft. The
difference never showed until a block was installed there, where it failed loudly — the `zed`
overlay's `emphasis:` names a rule that was not in the set. Resolved by adding **`ecosystem:defrag`**
as an activation (the project declares `ecosystems: defrag`), which separates *who operates the
repository* from *what it is built with*. The rule's `layer` is unchanged, because `layer` is a rank
and `activation` is the precise statement of what the rule depends on; this is the first rule where
the two say different things.

## Not migrated

- **Black Flag dark-mode rules.** `/Users/damo/code/defrag/blackflag/CLAUDE.md` is not in this
  Zed workspace, so its contents were not read. It is a candidate for
  `blackflag/.playbook/rules/` when that repo is added. The pointer rule in the global memory is
  a symptom of the problem this repository solves — one agent file telling an agent to go and
  read a different one.
- **`shared-crates/ui/_storybook-egui` conventions.** The screenshot workflow became
  `skills/widget-screenshot`; the registration detail became a project rule. The storybook's
  own `CLAUDE.md` conventions beyond that were not read.

## Status at the time of writing

Recorded on 2026-09-21. Superseded on 2026-10-25: every consuming repository now declares its own
`.playbook/project.conf` and carries both blocks — see
[`inversion-audit.md`](inversion-audit.md) §11. The list is kept because it says which files were
host-authoritative before the composer wrote them.

- **Nothing is installed.** No consuming repository has a managed block yet. `playbook check`
  against `shared-crates`, `cnft.dev-workers` and `archivist` currently reports "no
  agent-playbook block", which is correct but means the old files are still the live
  instructions.
- **The old files still exist.** `AGENTS.md` and `CLAUDE.md` in the consuming repos are
  untouched. When a block is installed, the repo's own file should be reduced to what is
  genuinely local — and in the two repos where `AGENTS.md` and `CLAUDE.md` duplicate each
  other, one should become a pointer.
- **The Zed workspace instructions still carry the old per-project rules.** They were the
  source material for the repositories' `.playbook/project.conf` files and are now redundant
  with them.
- **The `deepseek-flash` overlay is provisional.** It was written from the shape of the rule
  set, not from observed failures. See `models/deepseek-flash/overlay.conf`.

## Added since the consolidation

| Date | Rule | Incident |
| --- | --- | --- |
| 2026-09-29 | `rules/core/ownership-over-shared-state` | Building `crates/fetch-driver` in `mitos`, a compile-time tie between a request and the queue that issued it was not achievable without a lifetime that made the driver loop uncomputable. `Rc<RefCell<Queue>>` was offered, and declined — *“I feel like I've been bitten by Rc<RefCell<T>> implementations in the past.”* The design kept ownership and took a documented `Result` instead. |
| 2026-10-18 | `rules/org/defrag/macroquad-traps` | The `fight-macroquad` card pass in augminted-bots hit ten macroquad behaviours that fail silently with a wrong picture. The worst: the game was upside down in the window while twenty captures and a twenty-seed soak were clean, because all of them drew into render targets. The user found it on first play. |
| 2026-10-18 | `rules/org/defrag/look-at-the-game` | The same pass was done by capturing exact moments and fixing what they showed: the zoomed card's missing title, the vanished spaces in shrunk names, a sheen that tinted instead of glinting. The text report beside each capture was added afterwards, as a second check on text. |
| 2026-10-18 | `rules/org/defrag/rules-emit-events` | `deck-fight` feeds three clients. Wrong pile counts were fixed in the engine each time (`PileOp::Stripped`, the killing card's discard), so no client had to guess. |
| 2026-10-18 | `shared-crates/.playbook/rules/gamekit-takes-time-as-an-argument` | Exact-moment captures (`--at 1.25`) work only because nothing in the kit reads the clock. Written when the review harness moved into the kit. |
| 2026-10-18 | `cnft-dev-workers/.playbook/rules/metadata-resolution-chain` | The IIIF worker's first EVM adapter read the image URL from the collection-ownership DO, coupling a renderer to an ownership projection and failing for any collection the ownership worker had not imported. The Cardano chain (`asset-metadata` → `assets-resolve` → Koios) was the shape to copy. |
| 2026-10-18 | `rules/core/rest-over-graphql` | The Midnight IIIF investigation found that every Midnight indexer is GraphQL — including Blockfrost's preprod and mainnet endpoints — while the node JSON-RPC exposes only whole contract state and no event or path query. The user stated that GraphQL is a poor fit for server comms, especially Cloudflare-based, and asked for alternatives. The rule keeps GraphQL out of the request path: an offline builder or a REST facade, or no arm. |
| 2026-10-24 | `rules/core/git-is-the-users-domain` (tightened) | An agent staged new flake files in `construct2` with `git add -N` and `git add` so `nix develop` could see them, without being asked. The correction: *“You seem to be using git liberally — which I'd prefer you didn't.”* The index is now explicitly the user's; a flake Nix cannot see is a reason to ask the user to stage it. |
| 2026-10-29 | `rules/org/defrag/macroquad-scroll-momentum` | The staking site's wall of Perps scrolled by a hand-rolled offset that stopped dead when the finger lifted, while TOKEN ARENA's lists coasted after a flick through `Momentum`. The user asked for the arena's momentum on the wall and on macroquad scroll containers generally. `macroquad-widgets` gained `Scroll`, and the four hand-rolled offsets moved onto it. |
| 2026-10-30 | `rules/org/defrag/macroquad-one-modal-chrome` | The gamekit wallet modal drew its card, facts panel and pill buttons privately, while every other macroquad modal used the plain shared `sheet_card` with a slab Close button. The user called the wallet modal excellent and the staking Perp detail lacklustre, and asked for the reusable implementation to be drawn the wallet modal's way and used everywhere. The pieces moved into `macroquad-widgets` (`sheet_card` with `Sheet`, `sheet_surface`, `Pill`, `well`), and the cart, Perp detail, purchase sheet and fastbuy's detail sheet moved onto them. |
| 2026-11-08 | `rules/org/defrag/upstream-patch-readiness` | The miniquad fork adding `Conf::window_hidden` (`34bf014`) was verified on macOS and guarded on X11/Windows, but Wayland was only warned about, and the patch had not had the style pass miniquad's own code implies. The user declined a PR: *“I don't think the branch is ready for a PR given it's not supported on wayland, also I think it requires more engineering effort to match the miniquad style.”* The fork stayed pinned and local. |
| 2026-12-12 | `rules/org/defrag/link-dont-copy-across-repos` | Perpish moved from `hodlcroft/compositor` to `defrag-au/partners` on the day its roles were revised (sixteen roles, Reject 14, Herald added, names restored). Compositor's `docs/perps-canon.md` §5, the crate README and the book's reference had each copied the role table, and the canon doc had also copied the unfiled share and the root count; all were behind. The user asked for a cross-repo link instead of embedding. §5 now links `roles.psv` and the generated role reference, and keeps only its own "In the world" readings. |
| 2026-12-12 | `rules/core/git-is-the-users-domain` (tightened) | During the same move an agent ran `git switch -c` in the `partners` checkout to branch off `main`, relying on the rule's "branching for work is fine". The user rejected it: *“Please continue to request git operations from me.”* Creating or switching a branch is now something to ask for too. |

The sections above are the consolidation's own account. This one is for rules added since,
which start as preferences stated mid-session and are only rules once they are written down —
the reason `skills/capture-rule` exists.
