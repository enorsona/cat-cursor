//! Skin-authored movement limits in logical screen pixels per second.
//! Neither the display DPI nor the zoom of the artwork multiplies the limits.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MovementProfile {
    pub slow: f32,
    pub brisk: f32,
    pub run: f32,
    pub reverse: f32,
}

impl Default for MovementProfile {
    fn default() -> Self {
        Self {
            slow: 105.,
            brisk: 185.,
            run: 650.,
            reverse: 92.,
        }
    }
}

impl MovementProfile {
    /// Remap the pursuit curve through each designed speed without
    /// quantizing the actual step or losing personality changes.
    pub(crate) fn target(self, desired: f32) -> f32 {
        let base = Self::default();
        if desired <= base.slow {
            self.slow * (desired / base.slow)
        } else if desired <= base.brisk {
            self.slow
                + (self.brisk - self.slow) * ((desired - base.slow) / (base.brisk - base.slow))
        } else {
            self.brisk
                + (self.run - self.brisk) * ((desired - base.brisk) / (base.run - base.brisk))
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if !(1.0..=9000.).contains(&self.run)
            || !(1.0..=self.run).contains(&self.brisk)
            || !(1.0..=self.brisk).contains(&self.slow)
            || !(1.0..=self.run).contains(&self.reverse)
        {
            return Err(
                "movement requires 1 <= slow <= brisk <= run <= 9000 and 1 <= reverse <= run"
                    .into(),
            );
        }
        Ok(())
    }
}

/// User-tunable pursuit behaviour. Path tracking keeps the natural trailing
/// pacing while preserving `keep_distance` (including the projected head);
/// setting `track_path = false` with `give_way_scale = 0` and a high `run`
/// speed restores the original close-follow feel. `keep_distance = 0` keeps
/// the original tight follow.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FollowTuning {
    /// Follow the recorded pointer path with room/energy pacing. `false`
    /// steers straight at the live pointer.
    pub track_path: bool,
    /// 0 = never tires; 1 = default fatigue build-up.
    pub fatigue: f32,
    /// Minimum distance (logical pixels) from the pointer to the paw hotspot
    /// and projected head; `0` restores the original tight follow.
    pub keep_distance: f32,
    /// Multiplier for the distance stepped aside when the pointer is near.
    /// `0` disables the retreat completely and restores the original idle
    /// turn toward the viewer.
    pub give_way_scale: f32,
}

impl Default for FollowTuning {
    fn default() -> Self {
        Self {
            track_path: true,
            fatigue: 1.0,
            keep_distance: 32.0,
            give_way_scale: 1.0,
        }
    }
}

impl FollowTuning {
    /// Whether `keep_distance` is an always-on clearance, including the
    /// projected head. `0` restores the original tight follow.
    pub(crate) fn keeps_clearance(self) -> bool {
        self.keep_distance > 0.01
    }
}

/// Speed band of the actual body center, independent of an overlaid gesture.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum MovementMode {
    #[default]
    Idle,
    Slow,
    Brisk,
    Run,
    Reverse,
}

impl MovementMode {
    /// Clockwise from east, like the legacy move_* keys. Resolve without
    /// constructing a string for every frame.
    pub(crate) fn keys(self, dir: crate::Direction8) -> Option<(&'static str, &'static str)> {
        let (prefix, keys) = match self {
            Self::Slow => (
                "slow",
                [
                    "slow_e", "slow_se", "slow_s", "slow_sw", "slow_w", "slow_nw", "slow_n",
                    "slow_ne",
                ],
            ),
            Self::Brisk => (
                "brisk",
                [
                    "brisk_e", "brisk_se", "brisk_s", "brisk_sw", "brisk_w", "brisk_nw", "brisk_n",
                    "brisk_ne",
                ],
            ),
            Self::Run => (
                "run",
                [
                    "run_e", "run_se", "run_s", "run_sw", "run_w", "run_nw", "run_n", "run_ne",
                ],
            ),
            _ => return None,
        };
        Some((keys[dir.row_index() as usize], prefix))
    }
}
