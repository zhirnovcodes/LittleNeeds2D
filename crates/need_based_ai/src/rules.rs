//! The bridge rules of Documents/crates/need_based_ai.html, 4.1, as one pure function.

use actions::{Order, Target};
use ln_core::{ActionId, Decision};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The chain is idle: push the order.
    Start,
    /// The same action as the running one: keep it, refresh the priority.
    Keep,
    /// The score beats the priority by the margin: force the order.
    Preempt,
    /// The decision is forced (an urgency at its force_at): force the order whatever the priority.
    Force,
    /// Weaker: nothing; the next re-score asks again.
    Drop,
}

/// What to do with one fresh Decision, first match wins: idle starts; the same action is kept; a
/// forced decision forces; a score of priority + margin or more preempts; anything else is dropped.
pub fn bridge(d: &Decision, running: Option<ActionId>, idle: bool, priority: f32, margin: f32) -> Verdict {
    if idle {
        Verdict::Start
    } else if running == Some(d.action) {
        Verdict::Keep
    } else if d.forced {
        Verdict::Force
    } else if d.score >= priority + margin {
        Verdict::Preempt
    } else {
        Verdict::Drop
    }
}

/// The order a Decision asks for. A self-action (no target colour) has no target.
pub fn order_of(d: &Decision) -> Order {
    let target = if d.target_mask.is_empty() {
        None
    } else {
        Some(Target { pos: d.target, layer: d.target_layer, mask: d.target_mask })
    };
    Order { action: d.action, target }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ln_core::{ColorMask, Layer, Vec2};

    fn dec(action: u16, score: f32, forced: bool) -> Decision {
        Decision {
            action: ActionId(action),
            target: Vec2::new(3.0, 4.0),
            target_layer: Layer::Ground,
            target_mask: ColorMask::EMPTY,
            score,
            finished: false,
            forced,
        }
    }

    #[test]
    fn idle_starts_whatever_the_score() {
        assert_eq!(bridge(&dec(2, 0.1, false), None, true, 0.9, 0.2), Verdict::Start);
    }

    #[test]
    fn same_action_is_kept_even_when_forced() {
        assert_eq!(bridge(&dec(2, 0.3, true), Some(ActionId(2)), false, 0.6, 0.2), Verdict::Keep);
    }

    #[test]
    fn forced_forces_and_weaker_drops() {
        assert_eq!(bridge(&dec(5, 0.1, true), Some(ActionId(2)), false, 0.9, 0.2), Verdict::Force);
        assert_eq!(bridge(&dec(5, 0.55, false), Some(ActionId(2)), false, 0.4, 0.2), Verdict::Drop);
    }

    #[test]
    fn the_margin_is_inclusive() {
        assert_eq!(bridge(&dec(5, 0.6, false), Some(ActionId(2)), false, 0.4, 0.2), Verdict::Preempt);
        assert_eq!(bridge(&dec(5, 0.59, false), Some(ActionId(2)), false, 0.4, 0.2), Verdict::Drop);
    }

    #[test]
    fn order_has_a_target_only_with_a_colour() {
        let mut d = dec(2, 0.5, false);
        assert_eq!(order_of(&d).target, None);
        d.target_mask = ColorMask::from_bucket(3);
        let t = order_of(&d).target.expect("a target");
        assert_eq!((t.pos, t.layer, t.mask), (Vec2::new(3.0, 4.0), Layer::Ground, ColorMask::from_bucket(3)));
    }
}
