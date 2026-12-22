//! The action chain: the running action, its steps and the queue. Pure: advance() runs one tick of
//! one chain against a read-only context and returns what to write.

use arrayvec::ArrayVec;
use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use ln_core::{ActionId, ColorMask, Layer, LayerGroup, SimRng, Transform2, Vec2, DT};
use lod::LodState;
use maps::{ColorMap, NutritionMap, TexRect, WorldSize};
use pathfinding::Path;
use physics::MoveIntent;
use stats::{Bio, Stats};

use crate::bite::{Bite, SpawnRequest};
use crate::io::{ActionInput, ActionOutput, Outcome, StepState};
use crate::ids::template;
use crate::plugin::ActionsConfig;
use crate::rates::ActionRates;
use crate::sub::{Sub, SUB_KINDS};
use crate::subs::drift::Drift;

pub const MAX_STEPS: usize = 4;
pub const MAX_QUEUE: usize = 4;

/// A point and a layer the order is about, and the colour a tracking sub-action looks for (EMPTY: no
/// tracking). Set when ordered; the position follows a tracked colour while the action runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Target {
    pub pos: Vec2,
    pub layer: Layer,
    pub mask: ColorMask,
}

/// An action to run, with its target (None for a self-action).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Order {
    pub action: ActionId,
    pub target: Option<Target>,
}

#[derive(Clone, Debug)]
pub struct Running {
    pub order: Order,
    pub steps: ArrayVec<Sub, MAX_STEPS>,
    pub cursor: u8,
    /// Sim seconds in the current step.
    pub in_step: f32,
    /// Ticks in the current step: a tracking tick every track_every.
    pub ticks: u32,
}

#[derive(Component, Default, Debug)]
pub struct ActionChain {
    /// None: idle, milling about where it stopped (see `drift`).
    pub current: Option<Running>,
    pub queue: ArrayVec<Order, MAX_QUEUE>,
    /// A forced order, started the tick the running action stops (or at once when idle).
    pub pending: Option<Order>,
    /// The cancel token: raised by force and cancel on a running action; every sub-action sees it.
    pub canceling: bool,
    /// Sim seconds since the token was raised (the cancel timeout counts this).
    pub cancel_in: f32,
    /// The last action that ended, and how.
    pub last: Option<(ActionId, Outcome)>,
    /// Targets of actions that ended with Fail (self-actions have none), each once; the owner drains it
    /// (need_based_ai moves them into the creature's failed-attempt memory). Holds at most 4.
    pub fails: ArrayVec<(ActionId, Target), 4>,
    /// This tick's own bite, so Apply can skip self-damage.
    pub my_bite: Option<Bite>,
    /// The milling of an empty chain: anchored where the chain ran dry, None while an action runs.
    pub drift: Option<Drift>,
}

impl ActionChain {
    /// To the back of the queue. False when the queue is full.
    pub fn push(&mut self, o: Order) -> bool {
        self.queue.try_push(o).is_ok()
    }

    /// Clear the queue, raise the cancel token on the running action; `o` starts when it stops.
    pub fn force(&mut self, o: Order) {
        self.queue.clear();
        self.pending = Some(o);
        self.raise_token();
    }

    /// Clear the queue and the forced order, raise the cancel token: idle once the running action stops.
    pub fn cancel(&mut self) {
        self.queue.clear();
        self.pending = None;
        self.raise_token();
    }

    fn raise_token(&mut self) {
        if self.current.is_some() && !self.canceling {
            self.canceling = true;
            self.cancel_in = 0.0;
        }
    }

    pub fn current_action(&self) -> Option<ActionId> {
        self.current.as_ref().map(|r| r.order.action)
    }

    pub fn is_idle(&self) -> bool {
        self.current.is_none() && self.queue.is_empty() && self.pending.is_none()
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
    /// Steps skipped for their time limit, per sub-action kind.
    pub skipped: [u32; SUB_KINDS],
    /// Actions stopped by the cancel timeout.
    pub cancel_timeouts: u32,
}

impl Counts {
    pub fn add(&mut self, o: &Counts) {
        self.started += o.started;
        self.forced += o.forced;
        self.canceled += o.canceled;
        self.success += o.success;
        self.cancel_timeouts += o.cancel_timeouts;
        for k in 0..4 {
            self.fail[k] += o.fail[k];
        }
        for k in 0..SUB_KINDS {
            self.skipped[k] += o.skipped[k];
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
    pub st: &'a LodState,
    pub cfg: &'a ActionsConfig,
    pub world: WorldSize,
    /// The creature's own footprint and colour (from its Render), for vision's own-paint rule.
    pub own: TexRect,
    pub own_colour: Option<(LayerGroup, u8)>,
}

impl<'a> Ctx<'a> {
    fn input(&self, target: Option<Target>, in_step: f32, cancel: bool, track_due: bool) -> ActionInput<'a> {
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
            cancel,
            track_due,
            path: self.path,
            food: self.food,
            color: self.color,
            st: self.st,
            world: self.world,
            own: self.own,
            own_colour: self.own_colour,
        }
    }
}

/// Puts an order at the front of the queue (a full queue drops its last entry).
fn put_front(chain: &mut ActionChain, o: Order) {
    if chain.queue.is_full() {
        chain.queue.pop();
    }
    chain.queue.insert(0, o);
}

/// Ends the running action: disables its current step, records `last`. A forced order waiting in
/// `pending` goes to the front of the queue (it replaces `next`); otherwise `next` does.
fn finish(chain: &mut ActionChain, ctx: &Ctx, out: &mut Emit, outcome: Outcome, next: Option<Order>) {
    let Some(mut run) = chain.current.take() else { return };
    let i = ctx.input(run.order.target, run.in_step, false, false);
    let o = run.steps[run.cursor as usize].disable(&i);
    out.merge(&o);
    match outcome {
        Outcome::Success => out.counts.success += 1,
        Outcome::Canceled => out.counts.canceled += 1,
        Outcome::Fail(c) => out.counts.fail[c.index()] += 1,
    }
    chain.last = Some((run.order.action, outcome));
    if let (Outcome::Fail(_), Some(t)) = (outcome, run.order.target) {
        let _ = chain.fails.try_push((run.order.action, t));
    }
    chain.canceling = false;
    chain.cancel_in = 0.0;
    if let Some(p) = chain.pending.take() {
        out.counts.forced += 1;
        put_front(chain, p);
    } else if let Some(n) = next {
        put_front(chain, n);
    }
}

/// The current step is over (success, or skipped for its time limit): disable it and enable the next
/// one in the same tick; the last step ends the action with Success.
fn step_success(chain: &mut ActionChain, ctx: &Ctx, rng: &mut SimRng, out: &mut Emit, next: Option<Order>) {
    let Some(run) = chain.current.as_mut() else { return };
    let at = run.cursor as usize;
    if at + 1 >= run.steps.len() {
        finish(chain, ctx, out, Outcome::Success, next);
        return;
    }
    let target = run.order.target;
    let i = ctx.input(target, run.in_step, false, false);
    let o = run.steps[at].disable(&i);
    out.merge(&o);
    run.cursor += 1;
    run.in_step = 0.0;
    run.ticks = 0;
    let i2 = ctx.input(target, 0.0, false, false);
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
    chain.current = Some(Running { order: o, steps, cursor: 0, in_step: 0.0, ticks: 0 });
    out.counts.started += 1;
    let i = ctx.input(o.target, 0.0, false, false);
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

/// Step 4: update the current step once; act on its state, its time limit and the cancel timeout.
fn update_current(chain: &mut ActionChain, ctx: &Ctx, rng: &mut SimRng, out: &mut Emit) {
    let cancel = chain.canceling;
    if cancel {
        chain.cancel_in += DT;
    }
    let cancel_in = chain.cancel_in;
    let cfg = ctx.cfg;
    let Some(run) = chain.current.as_mut() else { return };
    run.in_step += DT;
    run.ticks += 1;
    // A step looks at once on its first tick, then every track_every ticks.
    let track_due = run.ticks == 1 || run.ticks % cfg.track_every.max(1) == 0;
    let at = run.cursor as usize;
    let i = ctx.input(run.order.target, run.in_step, cancel, track_due);
    let o = run.steps[at].update(&i, rng);
    // The sub-action moved its target (tracking): the running order keeps the new position.
    if let (Some(p), Some(t)) = (o.track_to, run.order.target.as_mut()) {
        t.pos = p;
    }
    out.merge(&o);
    let kind = run.steps[at].index();
    let limit = run.steps[at].time_limit(&cfg.step_time);
    let timed_out = cancel && cancel_in >= cfg.cancel_timeout;
    let over_time = run.in_step >= limit;
    let last_step = at + 1 >= run.steps.len();

    match o.state {
        StepState::Canceled => finish(chain, ctx, out, Outcome::Canceled, None),
        StepState::Fail(c) => finish(chain, ctx, out, Outcome::Fail(c), None),
        StepState::Success if cancel && !last_step => finish(chain, ctx, out, Outcome::Canceled, None),
        StepState::Success => step_success(chain, ctx, rng, out, o.next),
        StepState::Running if timed_out => {
            // Safety net: a sub-action that ignores the token is stopped anyway, and counted.
            out.counts.cancel_timeouts += 1;
            finish(chain, ctx, out, Outcome::Canceled, None);
        }
        StepState::Running if over_time => {
            out.counts.skipped[kind] += 1;
            step_success(chain, ctx, rng, out, None);
        }
        StepState::Running => {}
    }
}

/// One tick of one chain. Steps 1 to 5 of 4.4: pending order, start, update, stat costs. The caller
/// writes the result (steps 6 to 8 belong to the run system).
pub fn advance(chain: &mut ActionChain, ctx: &Ctx, rng: &mut SimRng, out: &mut Emit) {
    // A forced order waits for the running action to stop; an idle chain takes it now.
    if chain.current.is_none() {
        if let Some(p) = chain.pending.take() {
            put_front(chain, p);
        }
        chain.canceling = false;
        chain.cancel_in = 0.0;
    }
    start_if_idle(chain, ctx, rng, out);
    update_current(chain, ctx, rng, out);
    start_if_idle(chain, ctx, rng, out);

    // An empty chain mills about where it ran dry (Drift, like Idle) and pays the Idle cost while it stands. Every
    // running sub-action pays its own.
    if chain.current.is_none() {
        let i = ctx.input(None, 0.0, false, false);
        let drift = match chain.drift.as_mut() {
            Some(d) => d,
            None => {
                let mut d = Drift::NEW;
                out.merge(&d.enable(&i, rng));
                chain.drift.insert(d)
            }
        };
        let o = drift.step(&i, rng);
        if o.move_to.is_none_or(|m| m.speed == 0.0) {
            crate::io::add_idle_cost(&mut out.stat_rate, ctx.rates);
        }
        out.merge(&o);
    } else {
        chain.drift = None;
    }
}
