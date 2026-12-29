# Little Needs 2D 1.0.0: what the first playable build needs

The scope of version 1.0.0, the first build meant to be played rather than watched. Browser only. Read it next to [LittleNeeds2D-Game-Overview.md](LittleNeeds2D-Game-Overview.md), which describes the game today.

**Status: draft 10, scope agreed.** The order of work is:
1. Finalise what 1.0.0 contains, with complexity and estimates (this document).
2. Map every feature to a crate: an existing one or a new one (next document).
3. Foundation work (slice 0): clean up the crates, fix bacteria, genome, mixing rules, tuned starting numbers.
4. Build only what the **first playtest** needs, then playtest.
5. Build the rest of 1.0.0 only if the playtest says the decisions are interesting.

---

## 1. The game in one paragraph

**Little Needs 2D is an ecosystem keeper.** Before the pond starts, you **set it up**: you place rocks, choose which creatures live there and how many, and shape their traits within a budget, like a character builder. Then the pond runs and every creature decides for itself. You never steer an animal. You tend the pond: drop food, plant or clear grass, net creatures out or release new ones. In **build mode** you place and move walls and decorations. Each action costs **money**, which refills slowly. A run is a **scenario** with a goal, a win and a fail, or a **free pond** scored on biodiversity and stability.

### Design rules
1. **The player acts on the world, never on a creature's mind.** Tools are map writes, objects, or spawn and removal requests.
2. **Every tool has a price**: money plus a cooldown.
3. **The pond must be readable** before tools matter.
4. **A slow computer never kills creatures**, and the player cannot break the game by overfilling the pond (section 5).
5. **No creature kinds in code.** A creature is its DNA. Species are found by **genome** (section 6).
6. **The `sim` and `game` crates hold only connector logic, system order and UI.** Every rule lives in its own crate. Rendering gets its own crate too (section 10).
7. **Every new system can be tried alone in the testbed** before it is put together (view, build mode, movement).
8. **Goals, scenarios and score live in the simulation crates**, so the headless tool can play and balance them.
9. **Runs last 10 to 20 minutes** at ×1 to ×4.

---

## 2. Decisions so far

| Topic | Decision | Review |
|---|---|---|
| Direction | Ecosystem keeper, plus pond setup before the run (rocks, creatures, traits) | 1 |
| Rocks | **Placed only during setup.** Never move. Cheap. Keep their bool map per LOD as now. | 1, 2 |
| Object categories | **Rocks** (made once at start, 1-bit map, Perlin colour), **static** (walls and decorations, placed in build mode), **dynamic** (everything that changes in sim time). **Coral is a wall kind**, not its own category. Static objects reuse the static index and baselines: no new map, nothing per tick (section 9). | 2, 9 |
| Build mode | **Its own crate**, plus its own testbed minigame. **Everything that moves freezes, as in The Sims.** LOD and density painting near the camera stay live, and frozen creatures block building (section 9). | 2, 3, 9 |
| System groups | **Two groups**: a sim group that advances with the sim tick (paused by Pause and build mode, run N times per frame at ×N), and a live group that runs every frame (camera, LOD, viewport maps, body density painted from frozen positions, render, UI). Everything that moves a body is in the sim group (section 9). | 4, 9 |
| Walls | Add density, so they block bodies **and** paths (the path grid is built from the density map) | 3 |
| Rendering | **Its own crate**, needed for the playtest, with the **v0.1.0 textures**. A testbed view shows every object alone at every LOD. New graphics come after the playtest (section 10). | 2, 4 |
| `creatures` crate | **Removed.** It is the creature-kind list. Its sprites go to the render crate, its species files become data. | 3 |
| Money | **Pond energy is money.** One currency for tools and build mode. The playtest starts with a large amount. The economy is tuned after the playtest. | 4 |
| Bacteria | The low-FPS cause leaves gameplay. A population guard replaces it (section 5). Bacteria falls behind growth at ×4: a bug to fix. | 1 |
| DNA memory | **When the DNA pool takes too much memory, DNAs are killed**, picked by a chance that grows with how common their genome is (section 5) | 2, 4 |
| DNA samples | Samples on the `DnaMap` are **not tied to DNA entities**. Only when a female gets a chance to conceive does she check that the sample's DNA entity is still in the pool. | 4 |
| Environment events | **Visual only in 1.0.0** | 1 |
| Species identity | No creature-kind enum. Species = genome (section 6). | 1 |
| Genome key | Chain type, plus content where content changes what the chain does. **Not colour**: colour drift is expected and keeps the species. | 2 |
| Genome registry | **Extinct genomes leave the registry** once counted. Their totals go to global counters. | 2 |
| Mixing | Better conditions: snail and carp never mix. Cannibalism from mutation is fine (section 7). | 1 |
| Movement | **Inertia physics**: inertia (carried motion) is changed by actions each tick; **drag**, constant for an entity's lifetime, lowers it over time; actions brake by reducing it themselves; velocity = inertia + density push. **The only push is the density field**: no thrust logic, and facing does not affect movement. Dragging a fish out of the water is a dense object pushing it. **One model for every body at every LOD** (agreed): a cheaper model at coarse LOD would save almost nothing (section 8), so there is no hand-over. Checked by measurement (M1). | 2–6 |
| Turning | **Each action step always returns a target rotation** (the current rotation to keep it). Rotation has no drag and no momentum: it turns toward that direction at a turn rate from DNA (section 8). | 5, 6 |
| Entity LOD | Every dynamic entity has an **LOD component**, filled each frame from the **map LOD zone at its cell** (the same zones as the maps). Used by render and animation, and by any system that needs it later. | 4, 5 |
| Animation | A **low swim wiggle** for the playtest, in the render crate | 5 |
| Crate hygiene | Logic added during the v0.1.0 playtest moves out of `sim` and `game` | 1 |
| Starting numbers | Found by headless search before the playtest | 1 |
| Playtest first | Only what the playtest needs is built before it | 1 |

---

## 3. Feature list with estimates

### How these are estimated
Development is done with agents (package workflow: Opus writes the document, you approve, a cheaper agent writes the code and tests). **v0 and v0.1.0 together took about 2 weeks** this way: 15 crates, the headless tool, LOD, and the browser game. That sets the pace.

**Work** is in working days of you plus agents. It includes the document, your review and the implementation. It does **not** include waiting for long headless searches, which run overnight. **Complexity**: 1 = small, local change; 5 = touches many crates, new design, high risk.

Agents do not make three kinds of work faster: your review and approval of each document, playtests, and balance loops (run, read the report, retune). Refactors that touch every crate (0.2, 0.6) are also slower than new code, because each step must leave all existing tests green.

### Slice 0: foundation (before any feature)
| # | Item | Complexity | Work (days) |
|---|---|---|---|
| 0.1 | Crate audit: list the logic in `sim` and `game` that belongs elsewhere, check every crate matches the code after v0.1.0 | 2 | 0.5 |
| 0.2 | Move that logic into its own crates (bacteria, grass, soil, lifecycle, world gen, founders, watchdog, score are the likely ones, to confirm in 0.1) | 4 | 1.5–2 |
| 0.3 | Bacteria fix at ×4, population guard and DNA memory guard (section 5) | 3 | 1 |
| 0.4 | Genome id, genome registry with extinction offload, report tables (section 6) | 3 | 0.5–1 |
| 0.5 | **Render crate** with the v0.1.0 textures: drawing moves out of `game`, the testbed view of every object at every LOD, the entity LOD component, a low swim wiggle (section 10). Done before 0.6, so the sprites of the `creatures` crate have a home. | 3 | 1.25–1.75 |
| 0.6 | Remove the creature-kind enum and the `creatures` crate: species files become data, sprites go to the render crate, name, colour and UI grouping come from DNA and genome | 4 | 1–1.5 |
| 0.7 | **System groups**: the sim group (tick-driven, pausable) and the live group (every frame), section 9. Bacteria and every timer in the sim group count ticks only. | 2 | 0.5 |
| 0.8 | Mixing rules and the hybrid test in the headless tool (section 7) | 3 | 0.5–1 |
| 0.9 | Tuned starting numbers: headless search with the guards on, a default pond that swings but survives | 2 | 0.5 (+ overnight runs) |
| | **Slice 0** | | **7.25–9.75** |

### Slice 1: what the first playtest needs
| # | Item | Complexity | Work (days) |
|---|---|---|---|
| 1.1 | Event feed (typed sim events turned into text lines) | 2 | 0.5 |
| 1.2 | Follow camera | 1 | 0.25 |
| 1.3 | Population graph per genome, with event marks | 2 | 0.5 |
| 1.4 | Names, parents, children, generation, obituary in the creature panel | 2 | 0.5 |
| 1.5 | Money and cooldowns (placeholder prices, a large starting amount) | 1 | 0.25 |
| 1.6 | Tool: Food (pellet object on the food map) | 2 | 0.5 |
| 1.7 | Tool: Plant and remove grass (plants already spawn and die at runtime) | 2 | 0.25–0.5 |
| 1.8 | Tool: Net | 1 | 0.25 |
| 1.9 | Tool bar, brush preview, placement rules | 2 | 0.5 |
| 1.10 | Scenario goal block, win and fail checks in the sim, one scenario ("Balance") | 3 | 0.5–1 |
| 1.11 | Simple win and fail screens | 1 | 0.25 |
| | **Slice 1** | | **4.25–5** |

**First playtest = slice 0 + slice 1: about 11.5 to 14.75 working days, so 2.5 to 3 weeks.**

### Slice 2: the rest of 1.0.0 (after a good playtest)
| # | Item | Complexity | Work (days) |
|---|---|---|---|
| 2.1 | **New graphics** in the render crate, from what the playtest shows (art, creature animation, effects). Scope set after the playtest. | ? | ? |
| 2.2 | **Pond setup**: species on or off, counts, traits within a budget, rocks placed before tick 0 | 4 | 1.5–2 |
| 2.3 | **Build mode crate**: pause rules, place and move walls and decorations, static entities in the static index and baselines, object cap, physics blocking, batched apply; a testbed minigame (section 9). Path updates come free from the density map. | 4 | 1.5–2 |
| 2.4 | Tool: Release creatures | 2 | 0.25 |
| 2.5 | Tool: Medicine (acts on a bacteria outbreak in an area) | 2 | 0.5 |
| 2.6 | Pond score (biodiversity × stability, by genome) | 2 | 0.5 |
| 2.7 | Three more scenarios and the free pond, balanced headless | 3 | 1–1.5 (+ overnight runs) |
| 2.8 | Milestones in localStorage | 2 | 0.5 |
| 2.9 | Main menu, settings, scenario cards | 2 | 0.5–1 |
| 2.10 | First 30 seconds: start zoomed in on a creature, hints | 2 | 0.25–0.5 |
| 2.11 | Sound: ambient, UI, tools, event stings | 2 | 0.5–1 |
| 2.12 | Environment events, visual only: light rays, rain ripples, murky water, dusk tint | 2 | 0.5–1 |
| 2.13 | **Inertia physics and turning**: one model for all bodies, the new action interface (inertia change and target rotation from every step, every sub-action ported), drag, acceleration limit and turn rate in DNA, a testbed scene (section 8) | 4 | 1.5–2 (+ retune) |
| | **Slice 2** (without 2.1) | | **9–12.75** |

**Whole 1.0.0: about 20.5 to 27.5 working days, so 4 to 5.5 weeks**, plus the new graphics (2.1), which are sized after the playtest. Most of the risk is in 0.2, 0.6, 2.3 and 2.13. Inertia physics is the first thing to move to 1.1 if 1.0.0 must be smaller.

---

## 4. Not in 1.0.0

Save and continue a running pond, share links, species encyclopedia, DNA goals, music, new art, environment events that affect creatures, contagious disease, a heron, currents, rocks placed during the run, a water flow map.

---

## 5. Population and memory guards: replacing the low-FPS bacteria

### The problem
Today bacteria has two causes: a crowded pond and a slow browser. Without the slow-browser cause, the population can grow until the frame rate collapses, and with food and release tools a player can push it there on purpose. On top of that, **bacteria loses to growth at ×4** today.

### Hypotheses for the ×4 bug (to check in 0.3)
- **H1, skipped checks**: the population check runs only when `tick % check_ticks == 0`. If the tick counter ever moves by more than one per step at high speed, or the bacteria system runs on another schedule than the tick, checks are skipped.
- **H2, the kill rate is too low at any speed**: at 1000 animals the chance is 20% every 3 s and an outbreak kills about 1%, so roughly 0.7 deaths per second. Births of a thousand animals can be higher. Then ×4 only makes it visible sooner.
- **H3, wall time mixed with sim time**: the slow-browser hold and grace use wall seconds, the rest uses ticks. At ×4 the two drift apart.

Each is checked with headless runs at ×1 and ×4, comparing bacteria kills per sim minute. The fix makes bacteria depend **only on sim time**: it moves into the sim group (0.7), where every timer counts ticks.

### Population guard
1. **Food first.** The tuned default pond (0.7) should level off by itself because food runs out. This is the normal limit, and the interesting one.
2. **Soft cap: the pond gets crowded.** Above a soft limit, crowding lowers Comfort, so males spray less successfully and fewer females conceive. A real rule the player can read.
3. **Hard cap: no births.** At the hard limit, females do not conceive. The feed says "The pond is full".
4. **The hard cap is measured on the player's machine.** In the first 20 s the game measures sim time per tick and sets a cap that keeps 30 ticks per second at ×1. It can lower the cap later if the machine slows down. It only stops births.
5. **Speed falls back, never the creatures.** If the machine cannot keep ×4, the game runs as fast as it can and shows the real speed ("×4 → ×2.6").
6. **Tools respect the cap.** Release is refused above it.
7. **Bacteria stays a crowding event** (population cause only), at a rate that really balances births. It is shown as an outbreak in the feed, which is what Medicine acts on.

### DNA memory guard
The DNA pool is the set of **DNA entities**: one per living creature, plus one per fetus. DNA samples on the `DnaMap` are on the scene, **disconnected from the entities**: they do not keep a DNA alive. Only when a female gets a chance to conceive does she check that the sample's DNA entity is still in the pool. If it is gone, that sample fails. The pool can grow faster than the population, and memory in the browser is limited.
1. The DNA pool has a **memory budget** (bytes, measured from the count and the size of each DNA). The budget is a setting. The browser default keeps the pool well under the WebAssembly memory limit.
2. Over 100%: **DNAs are killed** until the pool is back under 90%, the way bacteria kills today: the creature loses its DNA and dies within 10 s, leaving a corpse. The feed shows it as an outbreak ("The pond is sick").
3. **Who dies is a chance calculation.** Each DNA's chance to be picked grows with how common its genome is (for example its genome's share of the pool, squared, normalised over the pool). A genome with a few animals is rarely hit, so a memory limit does not wipe out a rare species, but nothing is fully protected.
4. The headless report counts these deaths separately ("memory guard").

### Hypotheses to test before the playtest
- **G1**: with the slow-browser cause off and no tools, the tuned default pond levels off below the cap by food alone, for 30 sim minutes.
- **G2**: a player spamming food and release cannot drop the reference laptop below 30 ticks per second at ×1.
- **G3**: on a weak machine (browser throttled to a quarter of the CPU), the measured cap still leaves all species alive and the pond interesting.
- **G4**: bacteria kills per sim minute are the same at ×1 and ×4 (within noise).
- **G5**: in a 60-minute run with food spam, the DNA pool never passes its budget without the guard acting, and the guard's deaths stay a small share of all deaths.

G1, G4 and G5 are headless runs. G2 and G3 are browser checks with a scripted "player" that uses tools.

---

## 6. Genome: species without a creature-kind enum

### Goal
No code knows what a "snail" is. A creature is its DNA, picture and parameters. Species are **found**, not declared: the reports count how many species existed, which were new and which died out.

### What gets removed
Every place that names a kind in code: spawning by kind, the picture chosen by kind, report tables by kind, UI labels, colour lists. The species files stay (they are DNA). The name in the file becomes a **label** in the DNA (a heritable gene shown in the UI, copied with a suffix for new species, like "minnow-2"). The picture comes from the sprite-variant gene that already exists.

### The genome key
A genome describes **what a DNA can do**, not its exact numbers or colours. Two creatures with the same kinds of genes doing the same things are one species, however different their numbers and colours are.

1. When a DNA is created (founder, birth or mutation), walk its chains.
2. Make a **key** for each chain:
   - **Core chains** (body, physics, vision, stat rates, need curves, ageing…): the type only, for example `Body`.
   - **Advertiser chains**: `Advertiser:<action>:<layer pair>:<stats it changes>`, for example `Advertiser:Eat:Lower:Satiety`. The colour it looks for is **not** in the key, so colour drift never makes a new species.
   - **Danger chains**: `Danger:<layer pair>`, one key per danger chain, so the number of things a creature fears counts.
   - **Optional trait chains** (male, female, poop…): the type only.
3. Sort the keys and join them into one string: the **long genome id**.
4. Hash it with a fixed 64-bit hash (FNV-1a or xxHash64): the **genome hash**, the species key everywhere.
5. Store only the hash on each DNA. The long id is stored once per genome, in the registry.

With this key, a minnow and a carp are different species: the minnow has a Flee advertiser and the carp has none. A minnow that gains a new food, loses its fear of pike, or starts hunting becomes a new species.

### Genome registry
One resource in the simulation, keyed by genome hash:
- Per **living** genome: long id, label, first seen (time and parent genomes), alive count, births, deaths by cause, peak count.
- **Extinction**: when a genome's alive count reaches 0 and no fetus carries it, it is extinct. (DNA samples on the scene do not count: they do not keep a DNA alive.) Its row is **emitted once** as an event (the headless report writes it; the game feed shows "Last minnow-2 died"), its totals are **added to global counters**, and the row is **removed from the registry**.
- **Global counters**: genomes ever seen, new genomes, extinct genomes, and the total births and deaths of extinct genomes.

So the registry holds only living genomes, and its size follows the number of living species, not the length of the run.

### What the headless report gets
- A **species table**, one row per genome: the long id, label, first seen, parents, births, deaths by cause, peak, last seen, extinct yes or no and when. Rows for extinct genomes come from the extinction events.
- A **summary line**: species at start, species ever seen, new species, extinct species, alive at the end, deaths by the memory guard.

---

## 7. Mixing rules

### The problem
Today a female accepts a sample if the two DNAs share 60% of their optional genes, and she is blind to species. A mix of two very different DNAs can produce a creature that makes no sense. Nothing stops structurally different animals (snail and carp, or snail and crayfish, which share the Ground layer) from mixing if they meet.

### Proposed conditions (all must pass)
1. **Same collision layer.** A Ground animal and a Crowd animal never mix. **This already holds**: every DNA sample on the `DnaMap` has its collision layer, and the map keeps one set of samples per layer. So snail × carp cannot happen today. Snail × crayfish (both Ground) still can, and that is what rules 2 to 4 stop.
2. **Same body plan.** Both parents have the same set of **core** chain keys.
3. **Close genomes.** Keys in both ÷ keys in either is at least 0.85. The same genome always passes.
4. **Close bodies.** Adult body sizes are within 1.5× of each other.
5. **Weak hybrids.** A child of two different genomes has half the normal chance to conceive, so mixing does not turn the pond into a soup.

### How a child is built
- **Numbers blend** only inside a chain both parents have (as today).
- **Whole chains are inherited, not blended**, when only one parent has them: 50/50 as today, but advertiser and danger chains are taken as a whole unit.
- **Structural mutations** (copy or drop an advertiser or danger) stay as they are. They are the main source of new species.
- **Viability check at birth**: a child with no food advertiser, or no way to recover Energy, is stillborn. The report counts stillbirths per parent genomes.
- **Cannibalism is allowed.** If a mutation makes an animal hunt its own colour, that is a valid outcome. The report flags genomes that eat their own colour.

### Headless hybrid test
A mode that crosses every pair of founder species many times and reports acceptance, stillbirths and child genomes. Expected: snail × carp 0%, snail × crayfish 0%, minnow male × minnow female close to 100%.

---

## 8. Inertia physics and the entity LOD

### Today
Each body has **one velocity vector**. Every tick it is pulled toward the AI's wanted velocity with gain `move_gain / inertia` per second (8 per second for an inertia-1 fish, so the new speed is reached in about 0.1 s). Friction slows the body at 2 per second, and the body faces the way it moves. There is a small acceleration, but no glide: a fish stops almost dead and can never face one way while sliding another.

### Inertia physics: inertia, drag, velocity, facing
A **physics model**, not a fish feature. Every body uses it. **Actions drive it; physics only applies it.** (The existing `Drift` sub-action, the slow milling of Idle, is unrelated and keeps its name.)

| State | Kind | Who changes it |
|---|---|---|
| **Inertia** `I` | vector, m/s: the motion the body carries | **actions**, by returning a change each tick; **drag** lowers it over time |
| **Drag** `k` | number, 1/s, **constant for the entity's lifetime** (set at spawn from DNA) | nobody |
| **Velocity** `V` | vector, m/s: what moves the body this tick | physics: inertia plus the density push |
| **Facing** `θ` | angle | physics, turning toward the angle the action returns |

**One tick, in order:**
1. The action step returns an **inertia change** `ΔI` (m/s per second) and a **target rotation** `θ*`.
2. `I ← I + ΔI · dt` (an action speeds the body up, steers it, or brakes it by returning a change against `I`).
3. `I ← I · e^(−k · dt)` (drag lowers inertia with time).
4. `V = I + density push` (the only push is the density field, as today).
5. `position ← position + V · dt`.
6. `θ` turns toward `θ*` (below).

**What follows from it:**
- An action that stops returning a change lets the body **coast**: it glides on and slows down by drag alone. A fleeing minnow overshoots its hiding spot.
- **To stop, an action reduces inertia itself** (it returns a change against `I`). How hard it brakes is the action's choice.
- **How fast a body can change inertia** is a DNA value (its acceleration limit), so a pike rushes but cannot turn its rush quickly, and a minnow is nimble.
- Anything else that moves a body does it **through the density field**. Example: **dragging a fish out of the water** is a net object moving through the density map; its density pushes the fish, and the fish keeps its inertia when the net lets go.
- **Facing never changes how the body moves.** A fish can glide sideways after a sharp turn.
- Per-body values from DNA: drag, acceleration limit, turn rate. Heritable like every other gene. Ground animals get values that make them move about as they do today.

### Turning: each action returns a target rotation
Today the facing follows the velocity. In 1.0.0, **every action step returns a target rotation**, always. An action that wants to keep its facing **returns the current rotation**. There is no shared list of facing modes; each action decides for itself. Examples:

| Action step | Returns |
|---|---|
| Walking, running, fleeing, wandering | the angle of the inertia it is building |
| Socialize | the angle to its partner |
| Attack and Eat bites | the angle to the target (updated as it moves) |
| Sleep, Toilet | the current rotation |

**How the angle changes.** Rotation has **no drag and no momentum**. Each tick the facing turns toward the wanted angle by at most **turn rate × dt** (radians per second, from DNA), on the shorter way round, and stops there with no overshoot. That gives the "changes with time" feel without a second physics state. Two refinements, both DNA values:
- **Ease-in**: the turn per tick is also capped at a share of the remaining angle (for example 30%), so small corrections look smooth, not robotic.
- **Speed cost**: the turn rate drops at high speed (for example to half at top speed), so a pike in full rush banks in a wide curve, and a minnow can dodge it with a tight turn.

Turning is visual and readable (where an animal looks shows what it is doing), but it does not change the path. Paths change through inertia: the action's changes, the acceleration limit and drag decide how fast a body speeds up, slows down and changes course.

### The action interface
The step functions keep their shape (`enable`, `update`, `disable`, each taking `&ActionInput` and returning `ActionOutput`). What changes is what goes in and out.

```rust
/// Read by every step. New fields only; the rest stays as today.
pub struct ActionInput<'a> {
    // ... me, pos, size, layer, target, stats, bio, rates, cfg, in_step, cancel, ...
    /// The motion the body carries, m/s.
    pub inertia: Vec2,
    /// Current facing, radians (Transform2.rot).
    pub rot: f32,
    /// This entity's motion constants (from DNA at spawn, never change).
    pub motion: &'a Motion,
}

/// Per entity, set once at spawn from DNA.
pub struct Motion {
    /// 1/s: inertia decays by e^(-drag * dt) each tick.
    pub drag: f32,
    /// m/s²: the largest inertia change a step may return (longer vectors are clamped by physics).
    pub max_accel: f32,
    /// rad/s: how fast the facing turns toward the target rotation.
    pub turn_rate: f32,
}

/// What one step returns. Replaces `move_to: Option<MoveIntent>`.
pub struct ActionOutput {
    pub state: StepState,
    /// m/s per second, added to inertia this tick (times dt). Zero: coast on drag alone.
    /// Against the current inertia: brake.
    pub inertia_change: Vec2,
    /// Radians. Always set: the current rotation (`i.rot`) to keep the facing.
    pub rotation: f32,
    // ... path_goal, stat_rate, stat_once, bite, spawn, next, track_to stay as today ...
}

impl ActionOutput {
    /// Running, no inertia change (coast), keep the facing. Replaces Default, which cannot know `rot`.
    pub fn new(i: &ActionInput) -> Self;
    /// Brake to a stop, keep the facing. Replaces today's `stop(i)`.
    pub fn stop(i: &ActionInput) -> Self;
    /// Canceled, braking, keep the facing.
    pub fn canceled(i: &ActionInput) -> Self;
}

/// Helpers in io.rs that steps use, so each step does not redo the maths.
/// The change that moves inertia toward `speed` m/s at `to`, slowing on arrival (replaces MoveIntent).
pub fn steer(i: &ActionInput, to: Vec2, speed: f32) -> Vec2;
/// The change that takes `share` (0..1) of the current inertia away per second.
pub fn brake(i: &ActionInput, share: f32) -> Vec2;
/// The angle of `dir`, or `i.rot` when `dir` is about zero.
pub fn face(i: &ActionInput, dir: Vec2) -> f32;
```

**What physics gets instead of `MoveIntent`**: one component written by the action runner each tick, `MotionIntent { inertia_change: Vec2, rotation: f32 }`, plus the body's `Inertia(Vec2)` and `Motion`. The physics steps (apply the change, clamp to `max_accel`, drag, density push, integrate, turn) read only those. `MoveIntent` and the `move_gain` / `friction` settings go away. The move cost of a step (Satiety and Energy) is paid on the length of its inertia change, so braking and accelerating both cost, and coasting is free.

### Should coarse LOD use a cheaper model? No
- **Physics is the most expensive system** (3.15 ms per frame on average in the last report), but it has three parts: density fill, push and motion. **Density fill and push** read and write maps and are already LOD-based.
- **Motion is a small loop per body**: a few dozen float operations, no map reads. The inertia step adds about 10 to 20 operations per body (drag, a clamp and a clamped turn). For 6000 bodies that is a fraction of a millisecond.
- A cheaper model at coarse LOD would save part of that fraction and would cost: a hand-over each time a body crosses an LOD border, LOD borders that are visible on screen when zoomed out (a fish would snap into a different motion), and a population that behaves differently depending on where the camera is.
- **Decision: one inertia model everywhere.** There is no hand-over problem, because velocity and facing are always kept and always stepped the same way. Moving from LOD 1 to LOD 3 changes only the resolution of the density the body is pushed by, as it does today.
- **M1, to measure in 0.1**: add the existing `density_ms`, `push_ms` and `motion_ms` to the headless report, and check that motion is a small share. Then check again after 2.13: the inertia step must add under 10% to physics time. If it does not, the fallback is to step coarse-LOD bodies every second tick with a doubled dt, with the same model, not a different model.

### Entity LOD
- **Every dynamic entity has an LOD component**, filled **every frame** by a system in the live group from the **map LOD zone at its cell** (one lookup, the same zones as the maps; physics already finds each body's level from its centre).
- Used by the render crate (sprite size, wiggle only at fine LOD) and by any system that needs a per-entity detail level later.

### Testbed
A movement scene in the testbed: a few fish with inertia physics, steering to clicked targets, a second click point to face, a dense object to drag through them (the net case), velocity and facing drawn, to tune the feel before it goes into the game.

### Why it is complexity 4
It changes how every body speeds up and stops, so escape and hunting balance change. It needs a headless retune of the fish's speeds and the pike's catch rate after it lands.

---

## 9. Object categories and build mode

### Three categories of world objects
| Category | Made | Changes | Stored as | Examples |
|---|---|---|---|---|
| **Rocks** | once, at start (world generation and pond setup) | never | `MapStatic` entities, the **1-bit `RockBits` map** per layer group, colour from **Perlin noise**, as today | low and tall rocks |
| **Static** | in **build mode** | only in build mode (place, move, remove) | static entities, baked into the static baselines (below) | **walls** (corals are a wall kind), **decorations** |
| **Dynamic** | while the sim runs | every tick | as today: bodies with physics, and what the sim spawns and removes | creatures; also plants, poop, corpses, food pellets |

**Walls** are one group with several **kinds** (looks): a plain wall, coral, a log barrier, and so on. A kind only changes the picture and its numbers (density, comfort, cover). Coral is not a separate category.

### Static objects: memory and speed
The aim: static objects cost **nothing per tick** and very little memory, and changing them costs one local update.

**Two options were weighed:**
- **A byte map per cell** (like the rock bit map, but one byte per cell for a kind id): 1 MB per layer group at 1024 × 1024, 16 MB at 4096 × 4096, almost all of it empty, plus coarser levels. It would also duplicate what the baselines below already hold. Rejected.
- **A new position hash**: not needed. The maps crate already has one for statics, the **`StaticIndex`**: a grid of 8 × 8-cell blocks, each listing the statics that touch it, with a short overflow list.

**Chosen: reuse what rocks and the static baselines already do.**
- **One entity per object**, holding only its kind (a `u8` index into a shared kinds table), position, rotation and shape. A wall is a **capsule**: a segment and a width. Long walls are cut into segments of at most 8 m, so each touches few chunks. About 32 to 48 bytes per object. Colours, density, comfort, cover and pictures live once per kind in the kinds table.
- **Effects are baked into the `StaticBase` baselines** (density and comfort per level, cover), which exist today and are paid for already. The per-tick fills start from these baselines, so static objects cost **nothing per tick**, as rocks do now.
- **Lookups** (what is under the cursor, what a chunk raster must paint) go through the `StaticIndex`.
- **A change** (on leaving build mode) costs one `StaticIndex` rebuild (a single pass over all statics, rocks included) and **raster jobs only for the 64 × 64 chunks touched** by each object's old and new footprint, at every level. This is the same job the game already does when LOD zones move.
- **Limits**: a cap on the number of static objects (for example 500) and on total wall length, so the worst case is bounded. Shown in build mode ("Objects 212 / 500").

**S1, to measure when 2.3 lands**: with 500 static objects, leaving build mode after moving 20 of them takes under one frame (16 ms) on the reference laptop, and the objects add under 100 KB of memory.

### Build mode
A mode of its own, opened from the tool bar during the run. Its own **crate**, plus a **testbed minigame**: an empty pond with a few creatures, where you build and watch them react after, to test the rules and the batch apply alone.

**Everything that moves freezes, as in The Sims' build mode.** No creature moves, turns or wiggles, and no plant grows, while you build. That needs a clear split of the systems.

**System groups (also item 0.7).** Every system belongs to one of two groups:

| Group | Runs | Holds |
|---|---|---|
| **Sim group** | once per sim tick: 0 times while paused or building, N times per frame at ×N | needs and stats, AI, actions, **every physics step that moves a body (density push, inertia, integration, turning)**, reproduction, ageing, plants, bacteria and the guards, genome registry, money refill, scenario timers and goals |
| **Live group** | every frame, always | camera, LOD state, the entity LOD component, rebuilding the maps near the viewport, **painting body density from the frozen positions**, build mode, render, UI |

- **Physics is split across the groups.** Painting body density is a pure function of positions, so it may run in the live group: when you zoom and the LOD zones change, the density near the viewport is repainted at the right level from the frozen positions. Everything that **moves** a body (density push, inertia, integration, turning) is in the sim group, so **nothing can move while it is paused**. No push, no drift, no settling.
- **Render freezes too.** Motion interpolation holds its last frame (no blend between ticks while no tick runs), and the swim wiggle and other animations use **sim time**, so they stop.
- Every timer in the sim group counts **ticks**, never wall time, so ×4 runs the same pond four times faster (this is also the fix direction for bacteria, section 5). The game and the headless tool set up the same two groups. The headless tool simply never pauses.
- The same freeze applies to plain **Pause**.

**Placing.**
- You **place, move and remove walls and decorations**. A ghost shows where each fits (green) or not (red: on a rock, on a body, outside the pond, over the cap).
- **Creatures block building.** An object cannot be placed where its footprint overlaps the density of a body. The creatures are frozen, so you build around them.
- Placing, moving and removing have prices in **money**, the one currency of the game. For the playtest the player starts with a large amount, so prices do not limit play. The economy is tuned after the playtest.
- Changes are kept as a **pending list** in the build mode crate. The ghost checks against the maps plus the pending list.
- **On leaving build mode, all changes are applied in one batch** (see "A change" above). The path grid is built from the density map and already updates only the chunks whose density changed, so paths follow on their own.

### The static objects
| Object | Density | Blocks bodies | Blocks paths | Effect |
|---|---|---|---|---|
| **Wall** (kinds: plain, coral, log barrier…) | high, on its layers (tall kinds both layers) | yes | yes (through density) | splits the pond, shelter; coral and similar kinds also give comfort and cover |
| **Decoration** (shell, sunken log, statue) | none | no | no | comfort +0.8 around it, some cover on its layer |

---

## 10. Render crate

Needed **for the playtest** (item 0.5), with the **same textures as v0.1.0**. New graphics come after the playtest (item 2.1).

**What moves in.** All drawing leaves `game`: sprites and the atlas, shapes, plant drawing, poop, rocks, corpses, motion interpolation, picture LOD, layer fading, and later the environment visuals. It also takes the drawing part of the removed `creatures` crate: the sprite files, tinting (`multiply`) and the sprite per LOD (`at_lod`), now chosen by the sprite-variant gene and the label in DNA, not by a creature type. `game` keeps only the UI panels and the connectors.

**Testbed view.** A page that shows **every object kind on its own**: each creature picture, corpses, each plant at young and old age, poop, low and tall rocks, and later every wall kind and decoration.
- A **zoom** control that goes through every picture LOD (32, 16 and 4 px sprites, near plant dots and far layer textures), so the switch points can be checked.
- For animals: **rotation** (a slider and an auto-turn) and **animation**. There is no creature animation today: a creature is one picture that turns toward its heading and moves smoothly between ticks.
- **Low swim wiggle for the playtest**: the picture sways a few degrees around its facing, faster when the creature swims faster, still when it stops. Each creature has its own phase, so a school does not sway in step. Only at fine LOD. The view has a speed slider to check it.
- Tint controls (DNA colour, sex tint, corpse darkening).
- **No AI and no movement**: a single entity on a plain background. Moving objects are tested with the sim, not here.

---

## 11. Scenarios, score, milestones, screens, sound

- **Scenario file** = the existing settings JSON plus a goal block: story text, setup budget, locked species, allowed tools, starting money, win and fail conditions, time limit. Conditions count **labels or genomes**, never kinds ("labels starting with 'pike' alive ≥ 5", "genomes alive ≥ 4").
- **First playtest scenario, "Balance"**: all five founder species, default traits, food, grass and net on one money budget. Win: every founder label still alive at 15 min. Fail: any founder label extinct.
- **Pond score** = 100 × biodiversity × stability, by genome. Biodiversity: how many genomes are alive and how even their numbers are (a Shannon index). Stability: 1 minus the average swing of each genome's count over the last 3 minutes.
- **Environment events** change only the scene: light shafts, rain ripples, murky water, dusk tint, each with a feed line.
- **Milestones** (about 15, in localStorage), **main menu** (Play, Milestones, Settings, How to play), **first 30 seconds** (start zoomed in on one creature, hints) and **sound** (ambient, UI, tools, event stings; off until the first click) stay as in draft 1.

---

## 12. Risks

- **Crate cleanup (0.2) and enum removal (0.6) touch almost every crate.** They are refactors with no new behaviour. Do them one crate at a time, with existing tests green after each.
- **Genome granularity.** Without colour, two fish that differ only in what colour they fear or eat are one species. Check with headless runs that the number of genomes over 30 minutes is believable.
- **Mixing rules may stop most new species.** Speciation would then come only from structural mutation. Fine for 1.0.0, but check the new-species count.
- **Guards on weak machines** (G3, G5) decide whether the game is fair on low-end laptops.
- **Inertia physics** changes balance for every fish: hunting and fleeing start to depend on mass and drag (overshoot, stopping distance). Retune with the headless tool after 2.13.
- **Entity LOD every frame** is one pass over all dynamic entities per frame. It must stay one lookup of the LOD zone at the entity's cell.
- **Build mode updates** must stay local. Many walls moved in one session must not cause a slow frame on leaving build mode.
- **System groups (0.7)** touch the schedule of every crate. Any system that mixes wall time into sim logic will show up as a bug at ×4 or in build mode.

---

## 13. Open questions

None. The inertia model and the action interface in section 8 are agreed (review 8). Next step: the crate map (which crate each item goes into, new or existing), as the second document.
