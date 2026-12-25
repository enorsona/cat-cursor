//! Local pose channels. X is the cat's left, Y is up, Z points to its nose.
//! Angles are in radians. Only orientation channels interpolate across ±π.
use std::f32::consts::TAU;

fn angle(delta: f32) -> f32 {
    delta - (delta / TAU).round() * TAU
}

macro_rules! channels {
    ($name:ident { $($field:ident: $default:expr $(=> $wrap:ident)?),* $(,)? }) => {
        #[derive(Debug, Clone, Copy)]
        pub(crate) struct $name { $(pub $field: f32),* }

        impl Default for $name {
            fn default() -> Self { Self { $($field: $default),* } }
        }

        impl $name {
            pub fn lerp(self, other: Self, t: f32) -> Self {
                Self { $($field: self.$field + t * $($wrap)? (other.$field - self.$field)),* }
            }
        }
    };
}

channels!(Root {
    x: 0., y: 0., z: 0., roll: 0. => angle, pitch: 0. => angle, yaw: 0. => angle,
    pivot_y: 0., squash: 1.
});
channels!(Body {
    x: 0.,
    y: 0.,
    z: 0.,
    roll: 0.
});
channels!(Head { x: 0., y: 50., z: 22., yaw: 0. => angle, pitch: 0., roll: 0. });
channels!(Ear {
    pitch: 0.,
    splay: 0.
});
channels!(Leg {
    x: 0.,
    y: 0.,
    z: 0.,
    curl: 0.
});
channels!(Tail {
    lift: 35_f32.to_radians(), side: 0., curl_up: 40_f32.to_radians(), curl_side: 0.,
    wave: 0., phase: 0. => angle, ground: 1.
});
channels!(Eyes {
    open: 1.,
    look_x: 0.,
    look_y: 0.,
    happy: 0.,
    dizzy: 0.,
    phase: 0.
});
channels!(Spinner {
    alpha: 0.,
    phase: 0.
});
channels!(Shadow {
    alpha: 1.,
    scale: 1.
});
channels!(Fx {
    zzz: 0.,
    hearts: 0.,
    stars: 0.,
    impact_l: 0.,
    impact_r: 0.,
    purr: 0.,
    meow: 0.,
    loud: 1.,
    boil: 0.,
    phase: 0.
});

#[derive(Debug, Clone, Copy)]
pub(crate) struct Pose {
    pub root: Root,
    pub pelvis: Body,
    pub chest: Body,
    pub head: Head,
    pub ears: [Ear; 2],
    pub legs: [Leg; 4], // FL, FR, BL, BR
    pub tail: Tail,
    pub eyes: Eyes,
    pub mouth: f32,
    pub spinner: Spinner,
    pub shadow: Shadow,
    pub fx: Fx,
}

impl Default for Pose {
    fn default() -> Self {
        Self {
            root: Root::default(),
            pelvis: Body {
                y: 25.,
                z: -15.,
                ..Body::default()
            },
            chest: Body {
                y: 27.,
                z: 13.,
                ..Body::default()
            },
            head: Head::default(),
            ears: [Ear::default(); 2],
            legs: std::array::from_fn(|i| Leg {
                x: if i % 2 == 0 { 10. } else { -10. },
                z: if i < 2 { 17. } else { -17. },
                ..Leg::default()
            }),
            tail: Tail::default(),
            eyes: Eyes::default(),
            mouth: 0.,
            spinner: Spinner::default(),
            shadow: Shadow::default(),
            fx: Fx::default(),
        }
    }
}

impl Pose {
    pub fn lerp(self, other: Self, t: f32) -> Self {
        Self {
            root: self.root.lerp(other.root, t),
            pelvis: self.pelvis.lerp(other.pelvis, t),
            chest: self.chest.lerp(other.chest, t),
            head: self.head.lerp(other.head, t),
            ears: std::array::from_fn(|i| self.ears[i].lerp(other.ears[i], t)),
            legs: std::array::from_fn(|i| self.legs[i].lerp(other.legs[i], t)),
            tail: self.tail.lerp(other.tail, t),
            eyes: self.eyes.lerp(other.eyes, t),
            mouth: self.mouth + t * (other.mouth - self.mouth),
            spinner: self.spinner.lerp(other.spinner, t),
            shadow: self.shadow.lerp(other.shadow, t),
            fx: self.fx.lerp(other.fx, t),
        }
    }
}
