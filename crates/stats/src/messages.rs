use bevy_ecs::entity::Entity;
use bevy_ecs::message::Message;
use ln_core::Vec2;

/// Sent once per creature, the tick it dies.
#[derive(Message, Clone, Copy, Debug)]
pub struct Died {
    pub entity: Entity,
    /// Metres.
    pub pos: Vec2,
    pub cause: DeathCause,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DeathCause {
    Health,
    Starved,
}
