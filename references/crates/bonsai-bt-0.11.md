# bonsai-bt 0.11.0 (Sollimann/bonsai)

## At a glance

- Behaviour trees: build a `Behavior<A>` from combinators over your own action enum `A`, wrap it in
  `BT::new(tree, blackboard)`, and `tick` it with a closure that answers each `Action(A)` leaf.
- This sheet answers: **a stateless decision tree evaluated fresh at each "think"** in a
  deterministic, tick-based sim — the pattern in augminted-bots' `island-sim` (`npc.rs`) and
  hodlcroft/compositor's `compound-sim` (`undead.rs`). Read `## Decide once per think` first.
- The latest is 0.12.1; this sheet is for 0.11.0, which both org sims pin (0.12 was not in the
  offline cache at adoption). Re-check signatures before using it for 0.12.
- No default features; `serde` and `visualize` (petgraph, graphviz output) are opt-in, and `f32`
  switches `bonsai_bt::Float` from `f64` to `f32`. Needs `std`.

## Cargo.toml

```toml
bonsai-bt = { version = "0.11", default-features = false }
```

## Decide once per think

Keep everything that lasts on your own agent struct; the tree only decides. Conditions and
actions are both `Action(A)` leaves: the closure returns `Success`/`Failure` for each.
`Select` = first child that succeeds (priority list); `Sequence` = all children in order, stops
at the first failure.

```rust
use bonsai_bt::Behavior::{Action, Select, Sequence};
use bonsai_bt::{ActionArgs, Behavior, Event, Status, BT};

#[derive(Debug, Clone, Copy, PartialEq)]
enum Thought { Daylight, WallGaveWay, MakeForTheDark, Prowl, MakeForTheWire }

fn tree() -> Behavior<Thought> {
    use Thought::*;
    Select(vec![
        Sequence(vec![Action(Daylight), Action(MakeForTheDark)]),
        Sequence(vec![
            Action(WallGaveWay),
            Select(vec![Action(Prowl), Action(MakeForTheWire)]), // fallback if no route
        ]),
        Action(MakeForTheWire),
    ])
}

fn answer(yes: bool) -> (Status, f64) {
    (if yes { Status::Success } else { Status::Failure }, 0.0)
}

impl World {
    fn think(&mut self, i: usize) {
        // Build (or clone a cached) tree per think: a finished BT will not tick again.
        let mut bt = BT::new(self.tree.clone(), ());
        bt.tick(&Event::zero_dt_args(), &mut |args: ActionArgs<Event, Thought>, _: &mut ()| {
            match *args.action {
                Thought::Daylight => answer(!self.night),
                Thought::WallGaveWay => answer(self.gave_way(i)),
                Thought::MakeForTheDark => { self.send_home(i); answer(true) }
                Thought::Prowl => answer(self.prowl(i)), // false = no way there → next branch
                Thought::MakeForTheWire => { self.head_for_wire(i); answer(true) }
            }
        });
    }
}
```

- The closure may capture `&mut self` and act directly, as above. island-sim instead computes a
  read-only `Facts` struct first, writes decisions to a `Plan` blackboard
  (`BT::new(tree, plan)`, then `*bt.blackboard()`), and applies the plan afterwards — better when
  the actions are many and their effects should be reviewed in one place.
- Instant leaves (returning `Success`/`Failure` with `0.0`) resolve the whole tree in one `tick`.
  `bt.tick(..)` returns `Some((status, remaining_dt))`, and `None` once the tree has finished.

## The event type

`bt.tick(&e, ..)` needs `E: UpdateEvent`. `bonsai_bt::Event::zero_dt_args()` is the zero-time
event and is enough for discrete thinks; compound-sim uses it. A sim usually has its own `Event`
type already, so import bonsai's under an alias: `use bonsai_bt::Event as TreeEvent;`.
island-sim defines its own instead (same behaviour, more code):

```rust
use bonsai_bt::{UpdateArgs, UpdateEvent};
#[derive(Clone)]
struct Think;
impl UpdateEvent for Think {
    fn from_update_args(_: &UpdateArgs, _: &Self) -> Option<Self> { Some(Think) }
    fn update<U, F: FnMut(&UpdateArgs) -> U>(&self, mut f: F) -> Option<U> {
        Some(f(&UpdateArgs { dt: 0.0 }))
    }
}
```

## Other combinators (0.11)

`Wait(Float)`, `WaitForever`, `Invert(b)`, `AlwaysSucceed(b)`, `If(cond, then, else)`,
`While(cond, body)`, `WhileAll(cond, body)`, `WhenAll(v)`, `WhenAny(v)`, `After(v)`, `Race(v)`.
The time-based ones (`Wait`, `While` running across ticks) keep state inside the `BT`, so they
only work if the same `BT` lives across ticks and is fed real `dt` — the opposite of the
fresh-per-think pattern above.

## Gotchas

- **A tree that finished does not tick again** (`tick` returns `None`); call `bt.reset_bt()` or
  build a new `BT` each think.
- **`bonsai_bt::Timer` reads `std::time::Instant`**, which panics on `wasm32-unknown-unknown`.
  Do not use it in a sim that ships to the web (macroquad/miniquad); drive `dt` yourself, or use
  the stateless pattern with zero dt.
- **Float is `f64`** unless the `f32` feature is on — it is the tree's own time, not your sim's
  positions, so it does not touch a sim's determinism when every think uses `dt = 0`.
- **Leaves run in tree order, side effects included.** If actions draw from a seeded RNG, the tree
  order is part of the replay: a reordered `Select` changes every later draw. Conditions should
  not draw.
- **A failing action must leave no half-done effect** that the next branch has to undo — or, as in
  compound-sim's `Prowl`, the next branch must fully overwrite it.
- A `Sequence` of a condition then an action is the idiom for "if X then do Y"; prefer it to
  `If(..)` in a priority `Select`, since `If` makes the else-branch part of that node.
