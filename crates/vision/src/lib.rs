//! vision crate: see Documents/crates/vision.html
//! Near-sighted vision: a circle scan over maps' seen colour masks, with grass hiding what lies beneath.
//! Runs in core's TickSet::Behaviour, after maps' colour fill. Writes VisionResult; never moves a body.

pub mod components;
pub mod plugin;
pub mod scan;

use bevy_ecs::schedule::SystemSet;

pub use components::{Groups, LongRangeVision, NearSightedVision, VisionTarget, VisionTargets};
pub use plugin::{attach_system, long_range_scan_system, scan_system, VisionConfig, VisionMetrics, VisionPlugin};
pub use scan::{in_view, long_scan, scan, seen_at, View};

/// Order inside TickSet::Behaviour: attach, then scan.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VisionSet {
    Scan,
}
