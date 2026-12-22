# Little Needs 2D: what the game does today

A snapshot of the current build (December 2026), written for a game designer. It describes what is in the game now, not what is planned. Numbers come from the default pond the game loads. All of them are data-driven, so they can be tuned without code changes.

---

## 1. In one paragraph

Little Needs 2D is a top-down, real-time **ecosystem simulation of a pond**. About a thousand small animals of five kinds live there. Each one has seven needs and picks what to do by itself: eat, sleep, flock, flee, hunt, poop, mate. Plants grow, spread and die. Animals are born with DNA mixed from both parents, grow up, breed, and die of hunger or wounds. Their corpses feed scavengers. New species can appear by mutation. **The player only watches.** You can pan, zoom, pick a creature to see what it feels and plans, change the speed, and restart the world. There are no goals, no score on screen, and no way to act on the pond yet.

It runs in a web browser (Rust and Bevy, compiled to WebAssembly). The same simulation also runs with no graphics, as a test and balancing tool (section 11).

---

## 2. The world

### Size and units
- The world is a grid of **cells**. One cell is 10 cm. The default pond is **1024 × 1024 cells** (about 100 m × 100 m). The largest allowed size is 4096 × 4096.
- The edge of the world is the pond bank: a solid wall that pushes bodies back.
- Time runs in **ticks: 30 per second**. Every rate in this document is per sim second.

### Four layers in two pairs
The world is flat, with four "pseudo-heights" stacked on every cell:

| Layer | Pair | What lives there |
|---|---|---|
| Ground | Lower | Bottom dwellers: snails, crayfish; poop, corpses of bottom dwellers; low rocks |
| LowerGrass | Lower | Algae (and the base of every weed) |
| Crowd | Higher | Swimming fish: minnow, carp, pike; tall rocks |
| HigherGrass | Higher | The tops of tall weed |

- Animals live on Ground or Crowd only. These are the two **collision layers**: things on Ground never push things on Crowd, and the other way round. A fish swims over a snail.
- Eyes read a layer **pair** (Lower, Higher, or both).
- Grass on a pair hides part of what is under it on that pair: algae hides 70%, weed 60%. A minnow in a weed bed is harder for a pike to see.

### What is placed at the start
Everything is random from one **world seed**. The same seed gives the same starting pond.

- **Rocks**: about 4% of the area, 1.2 to 4 m across, irregular blob outlines. Some rocks are **tall**: they block both Ground and Crowd. Low ones block only the bottom. Rocks are grey, and Perlin noise picks the shade.
- **Soil**: a Perlin noise pattern leaves about 35% of the ground bare. Grass never grows there, so the pond has open sand patches and dense meadows.
- **Algae**: about 15% of the area, 0.2 to 0.6 m patches.
- **Weed**: about 10% of the area, 0.4 to 1.2 m patches.
- **Creatures**: they start in 4 square areas of 128 × 128 cells, one in the middle and three picked by the seed, so groups meet each other. Founders start at a random age between birth and half their lifespan.

### Plants (they are alive)
Algae and weed are one kind of plant with different settings:

| | Algae | Weed |
|---|---|---|
| Role | Food (lower pair) | Comfort and cover (reaches the upper pair) |
| Food | 2 per cell, regrows 0.05 per second | none |
| Comfort | 0 | +0.6 |
| Grows | slowly, stays low (up to 0.4) | grows tall (up to 2.0); from half height it also reaches HigherGrass |
| Lives | 600 s | 900 s |
| Spreads | from age 60 s, 5% chance per roll, onto free fertile ground next to it | from age 120 s, same rule |
| Colour | dark green, darker with age | blue-green, darker with age |

Plants start at random ages, so the pond never refreshes all at once. Eaten algae regrows. Dead plants leave room for seedlings.

### Comfort map
Every cell on each collision layer has a **comfort** value from -1 to +1. Sources add their value to the cells they cover, and half of it to a 1-cell ring around them:
- Weed: **+0.6** (the main source)
- Poop: +0.2
- A male animal: **-0.1**. A female animal: **+0.1**. Crowds of males make an area unpleasant; females make it pleasant.

A creature's Comfort stat follows the average comfort under its body (section 4).

### Food on the map
Algae, corpses and poop put **nutrition** on a food map of their layer pair. Bites take food from it.
- **Corpse**: food = body size² × 4. It rots to nothing in 30 s.
- **Poop**: food 20 to 80 depending on the species. It rots in 20 s.

---

## 3. The five creatures

| | Minnow | Carp | Pike | Snail | Crayfish |
|---|---|---|---|---|---|
| Role | Schooling grazer, prey | Heavy grazer | Apex predator | Cleaner, very slow | Slow hunter and scavenger |
| Layer | Crowd | Crowd | Crowd | Ground | Ground |
| Start count | 590 | 150 | 20 | 200 | 40 |
| Body size (cells) | 6 | 14 | 22 | 2 | 4 |
| Top speed (m/s) | 1.2 | 0.9 | **2.0** | 0.05 | 0.3 |
| Vision radius (m) | 1.5 | 2.0 | **4.0** | 0.8 | 1.4 |
| Sees | both pairs | both pairs | upper only | lower only | lower only |
| Body colour | blue | koi orange | crimson | yellow-lime | red-orange |
| Eats | algae | algae | minnows (kills, then eats the corpse) | algae, corpses, poop | algae, corpses, poop, and hunts snails |
| Flees from | pike | no (a pike scares it, but it has no Flee action) | – | – (crayfish scare it) | – |
| Lifespan (s) | 300 | 300 | 400 | 600 | 400 |
| Breeds from age (s) | 60 | 60 | 80 | 120 | 80 |
| Pregnancy (s) | 20 | 20 | 30 | 40 | 25 |
| Female rest after a birth (s) | 30 | 30 | 40 | 30 | 30 |
| Bite power | 20 | 20 | 40 | 8 | 15 |

Notes:
- Every species is defined in a **mother file and a father file**: two slightly different versions of the same species, such as a smaller, bluer male minnow. Founders are mixes of the two.
- **Sexes**: about 50/50. Males and females get a slight colour tint.
- **Ageing does not kill.** Age changes the body along curves. A young minnow is 30% of its adult size and grows to full size by 30% of its lifespan. Young animals are a little slower. Old animals heal at half speed. Animals die only of hunger or lost health (section 4).
- Animals **recognise each other only by colour**. A predator hunts "something blue on the upper layer", not "a minnow". A mutated minnow with a different colour could stop being prey.

---

## 4. Stats (the seven needs)

Every animal has seven stats from 0 to 100. **100 is always good** (Toilet 100 = empty bowel).

| Stat | Goes down when | Goes up when | Effect at low values |
|---|---|---|---|
| **Satiety** | moving, idling or sleeping (each costs a little), faster when running | eating (each bite adds food) | Below 10: a death roll every period. The chance rises as Satiety nears 0. This is **starvation**. |
| **Energy** | moving, biting, pooping | sleeping (about +12 per second) | Drives the Sleep need. |
| **Safety** | a danger is seen: drops **at once** to 100 minus the danger's strength (stronger when closer) | recovers slowly (+2 per second for the minnow) once the danger is gone or farther away | Drives Flee. A big drop interrupts the current decision. |
| **Health** | bitten by an attacker; lonely males slowly lose health | regenerates slowly, but only while Satiety and Energy are both above 50 | At 0: **death**. |
| **Comfort** | follows the comfort map under the body (weed good, crowds of males bad) | same | Changes how often males successfully spray (section 6). |
| **Social** | decays slowly over time (0.2 per second for the minnow) | socialising with its own kind | Males below 20 lose health ("loneliness"). Females do not. |
| **Toilet** | fills over time and with every bite | pooping resets it to 100 | Above 95% urgency the animal must go (forced). |

The game panel shows six of them as bars. Health is shown as a 4-step icon: great, middle, not good, almost dead.

**How animals die:** starvation (Satiety rolls) or Health reaching 0 (bites or loneliness). A dead animal leaves a corpse, drawn darker with its own picture.

---

## 5. How animals decide (the AI)

The model is **"needs and advertisers"**, close to *The Sims*:

1. **Vision.** Every half second each animal scans a circle around itself for the colours it cares about, on the layer pairs it can see. Grass hides part of what is under it. The scan returns how much of each colour it saw and where the nearest one is.
2. **Advertisers.** Each species has a list in its DNA: "this colour on this layer offers this action and changes these stats by this much." For example, for the minnow: dark green on the lower pair → Eat → Satiety +40. Blue on the upper pair → Socialize → Social +40. Crimson on the upper pair → Flee → Safety +60. Sleep and Toilet are self-advertised: they need nothing in view.
3. **Scoring.** Each option scores `colour weight × need weight × distance weight`:
   - **Need weight**: how much the action would relieve urgent stats. Urgency comes from a curve per stat, so 0 is very urgent and 100 is not urgent.
   - **Colour weight**: how much of that colour was seen, up to "enough" (for example 12 cells of algae).
   - **Distance weight**: closer is better, down to 0 at the advertiser's range.
4. **Choosing**:
   - **Forced**: if a stat is past its emergency point (Toilet 95%, Satiety 90% urgency for minnows), that action wins outright.
   - Otherwise the highest score wins. The current action gets a **15% stickiness bonus**, so animals do not flicker between choices.
   - **Wander** is always an option. It scores a little with the most urgent need, so a hungry animal that sees no food goes looking. If nothing scores at all, it wanders.
   - **Failed targets are remembered for 30 s.** An animal that could not reach some food does not try the same spot again and again.
5. **Switching.** A new choice replaces the running action only if it beats it by a **margin of 0.2** or is forced. Any action still running after 10 s is cancelled and re-decided.
6. **Interrupts.** A sudden Safety drop of 15 or more, or the end of an action, triggers a new decision on the next tick.

### The actions

| Action | What the animal does | Used by |
|---|---|---|
| **Wander** | walks to a random point within 4 m | all |
| **Idle** | mills about slowly within 1.5 m of where it stopped, with pauses | all (when nothing else runs) |
| **Eat** | plans a path to the food, walks there, bites until full (95) or the food is gone | minnow, carp, snail, crayfish |
| **Attack** | **runs** at the prey, keeps tracking it as it moves, bites until it dies | pike (minnows), crayfish (snails) |
| **Flee** | **runs** about 6 m away from the danger. It prefers escape spots with grass cover. | minnow |
| **Socialize** | walks to one of its own kind and mills about together until Social reaches 90. Males spray DNA meanwhile (section 6). | all |
| **Sleep** | stays in place until Energy reaches 90 | all |
| **Toilet** | stands still for 1 s, drops a poop, Toilet back to 100 | all |
| Rest | path to a spot, then sleep | defined, but no species uses it yet |

**Gaits**: Walk is 40% of top speed (50% for the snail). Run is top speed.

**Hunting in detail**: an attack bite stamps a small square of damage in front of the attacker. Any body of the target colour inside it loses Health. Bites come every 0.5 s. When the prey dies, it becomes a corpse, and the pike's next Eat decision targets the corpse. The pike eats meat only through corpses.

---

## 6. Reproduction and genetics

### Mating is indirect (a "scent" system)
- During Socialize, a **male** with Social at 60 or above sprays a DNA sample on the ground in front of him every 2 s. A spray succeeds with a base chance of 10% at neutral Comfort. The chance scales with Comfort: twice as likely at Comfort 100, never at 0. **Comfortable males breed more.**
- The sample stays on that spot for 60 s.
- A **mature, not pregnant, rested female** walking over samples tries them, newest first. Each one succeeds with a chance equal to how much of her body it covers. She is blind to who left it, and to its species.
- **Match check**: the two DNAs must be similar enough (60% of their optional genes in common). If not, she rejects it and waits a quarter of her rest time.
- **Pregnancy**: the fetus grows for the gestation time. The child is born just behind the mother and starts at age 0. Then the mother rests (30 to 40 s).

### DNA
- A creature's DNA is a list of **genes** ("chains" of 16 numbers each): body and speed, physics, vision, colour, stat rates, start stats, need curves, action rates, every advertiser, every danger, poop, genetics, male traits, female traits, ageing, AI margin and age curves. **Everything in the species file is heritable.**
- **Mixing**: for every gene both parents have, the child gets a random blend between them. A gene only one parent has is inherited 50/50.
- **Mutations (anomalies)**: 5% chance per gene that a value shifts by up to ±20%. There is also a chance of **structural** mutations: an advertiser or danger gene is copied under a new tag, or dropped. An animal can gain a new food preference or lose its fear of pike.
- **New species**: 1% chance per birth of a bigger jump. Any child whose gene set differs from both parents' is registered as a **new species**. It keeps its ancestor's picture.
- Founders are made from two "god parents": the mother and father files, each varied by ±15%. So the starting population already has natural variety.

---

## 7. Physics and movement

There are **no rigid-body collisions**. Bodies spread like a fluid:
- Every body and rock adds **density** to a density map of its collision layer. The density is highest at the body's centre and falls off toward its edges.
- Each body is pushed **down the density slope**, away from crowded cells. Rocks are very dense (50) and the pond bank is denser still (100), so they act as walls.
- Movement: the AI sets a wanted velocity, and the body accelerates toward it (inertia and friction come from DNA; the pike is heavier, inertia 3). The push from density is added on top and smoothed over ticks, so crowds settle instead of jittering.
- Bodies turn to face their direction of motion.
- Result: schools of minnows flow around rocks and each other, stack loosely, and spread out when crowded.

**Pathfinding**: A* on a coarse grid (4 × 4-cell nodes), per collision layer. Rocks block it. Big animals plan on coarser grids. Paths keep at most 8 waypoints and are re-planned as the animal goes. Only Eat (and the unused Rest) plan full paths. Other actions steer straight at their target and rely on the density push to slide around obstacles.

---

## 8. Population control: "bacteria"

To keep the browser running smoothly, the game has a built-in thinning mechanic, shown to the player as a **"Bacteria infection"** tag:
- **Crowded pond**: every 3 s, with a population of 1000 or more, there is a chance (20% at 1000, rising to 100% at 6000) that an infection starts. It kills 1% to 10% of the animals at random.
- **Low FPS**: if the simulation stays slow (over 15 ms of map work per tick for 5 s in a row), infections start with rising strength.
- Only one infection at a time. It lasts 3 s and does not start in the first 10 s of a game.
- Infected animals lose their DNA and die within 10 s, leaving corpses, which feed scavengers.

Design note: this is a technical safety valve presented as a world event. It could become a real mechanic, such as a disease that spreads by contact.

---

## 9. Graphics

### Overall look
- Top-down, flat 2D, with a **deep indigo water** background (RGB 19, 10, 77).
- The **lower pair** (ground and algae) is drawn at 60% brightness, so it reads as "deeper" than the swimming layer.
- **Weed tops** on the upper layer are drawn 75% opaque, so fish below them show through.
- Pixel-art style; the UI uses the pixel font Jersey 20.

### Creatures
- Each creature type has **one picture** (pixel art, drawn facing up), in three sizes: 32 px, 16 px and 4 px. The game picks the size that fits the current zoom.
- The picture is **tinted with the creature's own DNA colour**, so mutated colours are visible, and males and females are slightly tinted.
- Pictures smoothly turn toward the direction the animal faces.
- Motion is **interpolated** between the 30 Hz ticks, so movement looks smooth at any frame rate.
- **Corpses** use the dead creature's picture, drawn darker.
- Animals grow visibly as they age (young minnows start at 30% size).

### Plants, poop, rocks
- Plants are never plain squares. Close up (zoom 2.5 px per cell or more), each plant is drawn as **scattered 2 × 2 dots** in one of 64 random patterns, rotated and flipped. Plant colour shifts from young to old.
- From afar, plants are drawn from whole-world layer textures, one pixel per cell.
- **Poop**: a small brown ragged blob with notches and a hole.
- **Rocks**: grey irregular blobs. Perlin noise gives them darker and lighter shades. Tall rocks stand on both layers.

### Camera and view
- Zoom from **0.1 to 16 screen px per cell**. The game starts at 4. Zoom follows the mouse cursor, and the camera slides smoothly.
- The **Layer slider** (-1 to +1):
  - Toward -1, the upper layer (fish and weed tops) fades out, so you can see the bottom.
  - Toward +1, a solid water-coloured cover fades in over the bottom layers, so only the swimmers show.
- **Selection**: click a creature to select it. A white square frames it.
- **Corner minimap**: the whole pond (statics plus creatures as coloured dots), redrawn once a second, with the camera frame. Click or drag it to jump.

### Level of detail (invisible to the player, important for scale)
The simulation's maps (colour, density, food, comfort, DNA scent) are **full resolution near the camera and coarser farther away**, in up to four levels. Far-away animals still live, eat and breed, but on a coarser world. The detail follows the zoom and the speed. When the browser tab is hidden, everything drops to the coarsest level.

---

## 10. The player's interface (browser)

| Area | Contents |
|---|---|
| **Play bar** | Play/Pause, Slower and Faster buttons. Speed: ×0.5, ×1, ×2, ×3, ×4. The game always starts at ×1. |
| **Menu** | **New Run** (a new random world, after confirmation), **Restart** (the same world from time 0), **Open file** (load a settings JSON exported from the simulation tool) |
| **World info** (fold-out) | Time (minutes:seconds), Population, Births, Deaths, a **population-over-time graph**, and the Bacteria infection tag with its cause ("low FPS" or "crowded pond") |
| **FPS** (fold-out) | FPS and milliseconds per system (for development) |
| **Creature panel** (when one is selected) | its picture (click to re-centre the camera on it), name, sex, age, pregnant flag, Health icon, the six stat bars, the **action plan** (the steps of the current action, then queued actions, as icons), and the **needs list**: each advertiser with its urgency, the colour it looks for and its layer, most urgent first |
| **Layer and zoom sliders** | see section 9 |
| **Minimap** | see section 9 |

**Controls**
- Mouse: drag to pan, wheel to zoom at the cursor, click to select.
- Touch: one finger pans, two fingers pinch-zoom.
- Keyboard: arrows or WASD to pan, + and - to zoom, **Home** to fit the whole pond, **Space** to pause, **Esc** to close menus.

The layout adapts to small screens and phones.

---

## 11. The simulation tool (not player-facing, useful for balancing)

The same simulation runs **headless** (no graphics) from the command line:
- Runs a pond for a set time, possibly at high speed. It writes a **report** (an HTML page with population curves, births and deaths per species, causes of death, lifespans, performance) and a full settings file.
- Gives every run a **score** out of 100: survival, stability, reproduction, behaviour and performance.
- **Search mode** tries many random settings and nudges the best ones, to find balanced setups.
- A **catalog** page lists every run, sortable and with a calendar.
- Any run's settings file can be loaded into the browser game with Menu > Open file.

Everything in this document marked as a number (species stats, plant rates, spawn counts, bacteria thresholds, AI margins) can be changed through these settings and species files, with no code.

---

## 12. What is *not* in the game yet (worth knowing)

- **No player agency**: no goals, win or loss, economy, tools, feeding, placing, or spawning. It is a living aquarium you watch.
- **No sound or music.**
- **One picture per species.** The DNA already has a "sprite variant" gene, ready for more art.
- **No day and night, seasons, water currents, temperature or depth.**
- **No old-age death.** Lifespan only shapes the growth and decline curves.
- **Long-range vision exists in the engine but no species uses it.** The **Rest** action is also unused. The carp has no escape behaviour.
- **No save or load** of a running pond (only Restart, New Run, or loading starting settings).
- **The simulation is not deterministic by design.** The same seed gives the same *start*, but two runs then play out differently.
- Animals know each other **only by colour**. This is a deliberate rule that drives emergent effects (mimicry, accidental immunity after a colour mutation), and it is a strong lever for design.
