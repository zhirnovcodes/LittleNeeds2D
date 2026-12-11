//! The action chain: the running action, its steps and the queue. Pure: advance() runs one tick of
//! one chain against a read-only context and returns what to write.

use arrayvec::ArrayVec;
use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use ln_core::{ActionId, Layer, SimRng, Transform2, Vec2, DT};
use maps::{ColorMap, NutritionMap, WorldSize};
use pathfinding::Path;
use physics::MoveIntent;
use stats::{Bio, Stats};

use crate::bite::{Bite, SpawnRequest};
use crate::io::{ActionInput, ActionOutput, Outcome, StepState};
use crate::ids::template;
use crate::plugin::ActionsConfig;
use crate::rates::ActionRates;
use crate::sub::Sub;

pub const MAX_STEPS: usize = 4;
pub const MAX_QUEUE: usize = 4;

/// A point and a layer the order is about. Fixed when ordered.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Target {
    pub pos: Vec2,
    pub layer: Layer,
}

/// An action to run, with its target (None for a self-action).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Order {
    pub action: ActionId,
    pub target: Option<Target>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pending {
    Force(Order),
    Cancel,
}

#[derive(Clone, Debug)]
pub struct Running {
    pub order: Order,
    pub steps: ArrayVec<Sub, MAX_STEPS>,
    pub cursor: u8,
    /// Sim seconds in the current step.
    pub in_step: f32,
}

#[derive(Component, Default, Debug)]
pub struct ActionChain {
    /// None: idle, standing still.
    pub current: Option<Running>,
    pub queue: ArrayVec<Order, MAX_QUEUE>,
    /// Force / Cancel, applied at the start of the next run.
    pub pending: Option<Pending>,
    /// The last action that ended, and how.
    pub last: Option<(ActionId, Outcome)>,
    /// This tick's own bite, so Apply can skip self-damage.
    pub my_bite: Option<Bite>,
}

impl ActionChain {
    /// To the back of the queue. False when the queue is full.
    pub fn push(&mut self, o: Order) -> bool {
        self.queue.try_push(o).is_ok()
    }

    /// Stop the current action (its disable runs), clear the queue, run `o`.
    pub fn force(&mut self, o: Order) {
        self.pending = Some(Pending::Force(o));
    }

    /// Stop the current action, clear the queue: idle.
    pub fn cancel(&mut self) {
        self.pending = Some(Pending::Cancel);
    }

    pub fn current_action(&self) -> Option<ActionId> {
        self.current.as_ref().map(|r| r.order.action)
    }

    pub fn is_idle(&self) -> bool {
        self.current.is_none() && self.queue.is_empty()
    }
}

/// Counts of one tick's events. Summed into ActionsMetrics by the run system.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub started: u32,
    pub forced: u32,
    pub canceled: u32,
    pub success: u32,
    pub fail: [u32; 4],
}

impl Counts {
    pub fn add(&mut self, o: &Counts) {
        self.started += o.started;
        self.forced += o.forced;
        self.canceled += o.canceled;
        self.success += o.success;
        for k in 0..4 {
            self.fail[k] += o.fail[k];
        }
    }
}

/// What one advance() asks the run system to write, and the counts.
#[derive(Clone, Debug, Default)]
pub struct Emit {
    pub move_to: Option<MoveIntent>,
    pub path_goal: Option<Vec2>,
    /// Per sim s, by StatKind index: includes the effort of this tick.
    pub stat_rate: [f32; 7],
    pub stat_once: [f32; 7],
    pub bite: Option<Bite>,
    pub spawns: ArrayVec<SpawnRequest, 2>,
    pub counts: Counts,
}

impl Emit {
    fn merge(&mut self, o: &ActionOutput) {
        if let Some(m) = o.move_to {
            self.move_to = Some(m);
        }
        if let Some(p) = o.path_goal {
            self.path_goal = Some(p);
        }
        for k in 0..7 {
            self.stat_rate[k] += o.stat_rate[k];
            self.stat_once[k] += o.stat_once[k];
        }
        if let Some(b) = o.bite {
            self.bite = Some(b);
        }
        if let Some(s) = o.spawn {
            let _ = self.spawns.try_push(s);
        }
    }
}

/// Read-only view of one creature for one tick.
pub struct Ctx<'a> {
    pub me: Entity,
    pub t: Transform2,
    pub stats: &'a Stats,
    pub bio: &'a Bio,
    pub rates: &'a ActionRates,
    pub path: &'a Path,
    pub food: &'a NutritionMap,
    pub color: &'a ColorMap,
    pub cfg: &'a ActionsConfig,
    pub world: WorldSize,
}

impl<'a> Ctx<'a> {
    fn input(&self, target: Option<Target>, in_step: f32) -> ActionInput<'a> {
        ActionInput {
            me: self.me,
            pos: self.t.pos,
            size: self.t.size,
            layer: self.t.layer,
            target,
            stats: self.stats,
            bio: self.bio,
            rates: self.rates,
            cfg: self.cfg,
            in_step,
            path: self.path,
            food: self.food,
            color: self.color,
            world: self.world,
        }
    }
}

/// Ends the running action: disables its current step, records `last`, puts `next` at the front.
fn finish(chain: &mut ActionChain, ctx: &Ctx, out: &mut Emit, outcome: Outcome, next: Option<Order>) {
    let Some(mut run) = chain.current.take() else { return };
    let i = ctx.input(run.order.target, run.in_step);
    let o = run.steps[run.cursor as usize].disable(&i);
    out.merge(&o);
    match outcome {
        Outcome::Success => out.counts.success += 1,
        Outcome::Canceled => out.counts.canceled += 1,
        Outcome::Fail(c) => out.counts.fail[c.index()] += 1,
    }
    chain.last = Some((run.order.action, outcome));
    if let Some(n) = next {
        if chain.queue.is_full() {
            chain.queue.pop();
        }
        chain.queue.insert(0, n);
    }
}

/// The current step succeeded: disable it and enable the next one in the same tick; the last step ends the action.
fn step_success(chain: &mut ActionChain, ctx: &Ctx, rng: &mut SimRng, out: &mut Emit, next: Option<Order>) {
    let Some(run) = chain.current.as_mut() else { return };
    let at = run.cursor as usize;
    if at + 1 >= run.steps.len() {
        finish(chain, ctx, out, Outcome::Success, next);
        return;
    }
    let target = run.order.target;
    let i = ctx.input(target, run.in_step);
    let o = run.steps[at].disable(&i);
    out.merge(&o);
    run.cursor += 1;
    run.in_step = 0.0;
    let i2 = ctx.input(target, 0.0);
    let o2 = run.steps[at + 1].enable(&i2, rng);
    out.merge(&o2);
    if let StepState::Fail(c) = o2.state {
        finish(chain, ctx, out, Outcome::Fail(c), None);
    }
}

/// Starts the front of the queue: builds its template and enables step 0.
fn begin_front(chain: &mut ActionChain, ctx: &Ctx, rng: &mut SimRng, out: &mut Emit) {
    let o = chain.queue.remove(0);
    let steps = template(o.action, ctx.cfg);
    chain.current = Some(Running { order: o, steps, cursor: 0, in_step: 0.0 });
    out.counts.started += 1;
    let i = ctx.input(o.target, 0.0);
    let Some(run) = chain.current.as_mut() else { return };
    let r = run.steps[0].enable(&i, rng);
    out.merge(&r);
    if let StepState::Fail(c) = r.state {
        finish(chain, ctx, out, Outcome::Fail(c), None);
    }
}

fn start_if_idle(chain: &mut ActionChain, ctx: &Ctx, rng: &mut SimRng, out: &mut Emit) {
    while chain.current.is_none() && !chain.queue.is_empty() {
        begin_front(chain, ctx, rng, out);
    }
}

/// Step 4: update the current step once; act on its state.
fn update_current(chain: &mut ActionChain, ctx: &Ctx, rng: &mut SimRng, out: &mut Emit) {
    let Some(run) = chain.current.as_mut() else { return };
    run.in_step += DT;
    let i = ctx.input(run.order.target, run.in_step);
    let o = run.steps[run.cursor as usize].update(&i);
    out.merge(&o);
    match o.state {
        StepState::Running => {}
        StepState::Success => step_success(chain, ctx, rng, out, o.next),
        StepState::Fail(c) => finish(chain, ctx, out, Outcome::Fail(c), None),
    }
}

/// One tick of one chain. Steps 1 to 5 of 4.4: pending calls, start, update, stat costs. The caller
/// writes the result (steps 6 to 8 belong to the run system).
pub fn advance(chain: &mut ActionChain, ctx: &Ctx, rng: &mut SimRng, out: &mut Emit) {
    match chain.pending.take() {
        None => {}
        Some(Pending::Cancel) => {
            finish(chain, ctx, out, Outcome::Canceled, None);
            chain.queue.clear();
        }
        Some(Pending::Force(o)) => {
            if chain.current.is_some() {
                out.counts.forced += 1;
            }
            finish(chain, ctx, out, Outcome::Canceled, None);
            chain.queue.clear();
            chain.queue.push(o);
        }
    }
    start_if_idle(chain, ctx, rng, out);
    update_current(chain, ctx, rng, out);
    start_if_idle(chain, ctx, rng, out);

    // An empty chain stands still and pays the Idle cost. Every running sub-action pays its own.
    if chain.current.is_none() {
        crate::io::add_idle_cost(&mut out.stat_rate, ctx.rates);
    }
}
