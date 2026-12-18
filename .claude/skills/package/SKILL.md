---
name: package
description: Little Needs 2D package (crate) workflow. Use whenever the user asks to "do", start, design or build a package/crate (core, maps, physics, pathfinding, vision, stats, needs, actions, dna, sim, game, testbed). First a short HTML tech document written by the main Opus session, then the user's approval, then implementation by a low-cost agent.
---

# Package workflow

Every crate of Little Needs 2D goes through three gates. Never write crate code before gate 2. Cost and time matter: a document should take minutes, not 10+ minutes of agent time.

## 1. Tech document (written by the main session, Opus)

1. Read only what is needed: grep the crate's card and tests from `Documents/LittleNeeds2D-v0-Crates.html` and the relevant GDD sections (`Documents/LittleNeeds2D-GDD.html`) as text, not whole HTML files. Read the docs of crates it depends on (`Documents/crates/<dep>.html`) only for the parts it uses.
2. Bevy first: before designing anything, check what Bevy 0.20 already provides (bevy_time clocks and FixedUpdate, bevy_math types, bevy_app plugins, bevy_ecs messages, bevy_color, bevy_tasks / par_iter, bevy_log, bevy_platform). Use it. Write custom code only where Bevy has nothing or it clearly doesn't fit, and say why in the document. Keep it simple: no hand-rolled clocks or schedules, nothing designed for reproducibility. Time = Bevy's Time<Virtual> speed + FixedUpdate running systems as many times per frame as needed.
3. If there are open choices that change the design a lot, ask the user BEFORE writing (one AskUserQuestion), so the document is never rewritten mid-way.
4. Write `Documents/crates/<crate>.html` yourself (the main session is Opus and already has the context; do not spawn a cold agent that has to re-read everything). If it must be an agent, use `model: "opus"`, give it a short plain-text brief with every decision already made, and never send changes mid-run.
5. Keep it short: plain HTML, about 150–250 lines, minimal CSS, no decorative diagrams. One small diagram only if it explains the mechanism.
6. NEVER publish to the Claude website (no artifacts, no publish tools, no Claude Docs). Give the user the local file path.

Contents of a tech document:
- Purpose, in / out of scope, dependencies (Cargo deps)
- File layout of the crate
- Public types, components, resources, systems and functions with Rust signatures and field meanings
- How it works: algorithms, data layout, memory, threading rules (one writer per cell; the simulation is NOT deterministic, never design for reproducibility)
- Plugin: what it inserts, schedule and set of each system
- Lightweight HTML host page: N test entities with random colours and parameters (N and seed adjustable), controls, views, metrics, log
- `examples/run.rs`: JSON metrics only (no ASCII output anywhere)
- Tests from the crates page, each with how it is implemented
- Decisions for the user, each with a recommendation
- Definition of done

## 2. Approval

Stop and wait. Revise with small edits until the user approves. Tests need no separate approval: add, remove or rewrite them as the design needs, as long as every test follows the tests skill rules (guarantees only, at most 3 frames, deterministic set-ups, no behaviour or timing).

## 3. Implementation (low-cost agent)

After approval, spawn one `Agent` with `model: "haiku"` with the approved document path as its spec. It implements the crate, the host page and the tests, and runs `cargo test --workspace --release` (always the whole workspace and always release: `-p` or a debug build makes a second copy of Bevy in `target/`; add `--test <name>` to build and run one test file). Review its work, report results honestly (failing tests included).
