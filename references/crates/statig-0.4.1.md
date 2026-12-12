# statig 0.4.1 (mdeloof/statig)

## At a glance

- Hierarchical state machines from one `#[state_machine]` proc macro over an `impl` block.
  `no_std`, no runtime deps; `macro` is a default feature (`statig_macro` 0.4.0).
- This sheet answers: one machine per simulated agent, driven by events, acting on a large
  external world passed in as **context** — the shape `compound-sim`'s `mind.rs`
  (hodlcroft/compositor) uses. Read `## Drive many machines from a world that owns them` first.
- Traps hit on adoption: generated state constructors are **private to the module**; `initial()`
  takes **no arguments**; the lazy `StateMachine` has **no `Debug`**; state-local `Vec` fields trip
  clippy's `ptr_arg`. See `## Gotchas`.
- The `proc-macro-error2` future-incompatibility notice in every build comes from statig_macro.

## Cargo.toml

```toml
statig = { version = "0.4.1", features = ["macro"] }  # `async`, `serde`, `bevy` are opt-in
```

## Define a machine with state-local data and an external context

State-local storage = the handler's `&mut` parameters; the macro turns each state into an enum
variant with those fields (`Activity::Walking { route, next }`) and a constructor fn
(`Activity::walking(route, next)`). `ctx` and `cue` are renamed from the defaults `context`/`event`.

```rust
use statig::prelude::*;

#[derive(Debug, Clone, Default)]
pub(crate) struct Mind; // shared storage; can be empty when everything lives in context

#[derive(Debug, Clone)]
pub(crate) enum Cue { Place(Activity), Tick, Dusk }

pub(crate) struct Ctx<'a> { pub(crate) world: &'a mut World, pub(crate) i: usize }

#[state_machine(
    initial = "Activity::unplaced()",
    state(name = "Activity", derive(Debug, Clone)),
    superstate(derive(Debug)),
    event_identifier = "cue",
    context_identifier = "ctx",
    visibility = "pub(crate)"
)]
impl Mind {
    #[state]
    fn unplaced(cue: &Cue) -> Outcome<Activity> {
        match cue {
            Cue::Place(a) => Transition(a.clone()),
            _ => Handled,
        }
    }

    #[state]
    fn standing(ticks: &mut u32, ctx: &mut Ctx<'_>, cue: &Cue) -> Outcome<Activity> {
        match cue {
            Cue::Tick if *ticks > 0 => { *ticks -= 1; Handled }
            Cue::Tick => Transition(ctx.world.decide(ctx.i)),
            _ => Handled,
        }
    }

    #[state(superstate = "moving")]
    #[allow(clippy::ptr_arg)] // the param type IS the field type: `&mut [T]` would be unsized
    fn walking(route: &mut Vec<[f32; 2]>, next: &mut usize, cue: &Cue) -> Outcome<Activity> {
        match cue {
            Cue::Tick => { *next += 1; if *next >= route.len() { Transition(Activity::standing(0)) } else { Handled } }
            _ => Super, // defer to `moving`
        }
    }

    #[superstate(entry_action = "set_off", exit_action = "come_to_rest")]
    fn moving(cue: &Cue) -> Outcome<Activity> { let _ = cue; Handled }

    #[action]
    fn set_off(ctx: &mut Ctx<'_>) { ctx.world.agents[ctx.i].walking = true; }

    #[action]
    fn come_to_rest(ctx: &mut Ctx<'_>) { ctx.world.agents[ctx.i].walking = false; }
}
```

- `Outcome`: `Handled`, `Transition(state)`, `Super` (pass to the superstate; above the topmost
  state an implicit `Top` treats everything as handled).
- Transition order: exit actions up to the common ancestor, then entry actions down. **A
  transition to the same state exits and re-enters only that leaf**, never its superstate — so a
  superstate's entry/exit is a safe place for a flag that must hold across self-transitions.
- Handlers and actions need no `&mut self`; take only what they use.

## Drive many machines from a world that owns them

The world holds `Option<InitializedStateMachine<Mind>>` per agent. To handle a cue, lift the
machine out (so the world can be lent as context), handle, put it back. Other agents' states stay
queryable meanwhile; only this one reads as `None`.

```rust
use statig::blocking::InitializedStateMachine;

impl World {
    pub(crate) fn tell(&mut self, i: usize, cue: &Cue) {
        let Some(mut mind) = self.agents[i].mind.take() else { return };
        mind.handle_with_context(cue, &mut Ctx { world: self, i });
        self.agents[i].mind = Some(mind);
    }

    /// `initial()` cannot depend on data, so every machine starts `unplaced` and is placed.
    pub(crate) fn place(&mut self, i: usize, start: Activity) {
        let mut ctx = Ctx { world: self, i };
        let mut mind = Mind.uninitialized_state_machine().init_with_context(&mut ctx);
        mind.handle_with_context(&Cue::Place(start), &mut ctx);
        self.agents[i].mind = Some(mind);
    }
}

// Reading another agent's state:
// self.agents[j].mind.as_ref().map(|m| m.state())  -> Option<&Activity>
```

Jobs that recruit agents (`a mend`, `board the vehicle`) send a cue (`Cue::Call { route, then }`)
that only the free state answers, rather than overwriting the agent's state from outside.

## Machine types and what they implement

| Type | Made by | Debug | Clone | Default | Notes |
| --- | --- | --- | --- | --- | --- |
| `StateMachine<M>` | `.state_machine()` | **no** | yes | if `M: Default` | lazily inits on first `handle` |
| `UninitializedStateMachine<M>` | `.uninitialized_state_machine()` | yes | yes | no | `.init()` / `.init_with_context(&mut ctx)` |
| `InitializedStateMachine<M>` | the init above | yes | yes | no | use this inside a `#[derive(Debug, Clone)]` world |

`IntoStateMachineExt` (in the prelude) supplies the two constructors. `.state()` reads the current
state; `inner_mut`/`state_mut` exist but are `unsafe`.

## Gotchas

- **Generated constructors are private** (`fn walking(..) -> Self`, no visibility), whatever the
  handler's or `visibility = ...`'s visibility. Outside the macro's module, build variants as struct
  literals: `Activity::Walking { route, next: 1 }`. Variants with no fields are `Activity::Aboard {}`.
- **`initial = "..."` is a static expression** — no access to `self` or data. Start in a
  placeholder state and transition with a placement event (above).
- **Field type = handler parameter type.** `&mut Vec<T>` is required for a `Vec` field; clippy's
  `ptr_arg` fires — allow it on that handler with the reason.
- **A superstate's handler is not where shared state lives**: superstates borrow the child's
  fields by matching parameter name; keep them to `Super`-catching and entry/exit actions.
- **Day/night-style modes are better as events than superstates** when every leaf exists in both
  modes — a superstate per mode doubles the leaves.
- **Context lifetime**: write `ctx: &mut Ctx<'_>` in every handler/action; the macro infers
  `Context<'ctx> = Ctx<'ctx>` from it.
- **Determinism**: statig adds no randomness or allocation of its own; a faithful port of a
  hand-rolled `enum Task` + `match` to statig can be byte-identical (compound-sim's
  `examples/digest.rs` checked exactly that).
