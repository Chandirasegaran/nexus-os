//! "Reduce motion" and the fallback for slow machines.

use crate::Spec;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Policy {
    #[default]
    Full,
    /// Keep fades, drop all movement and scaling.
    FadesOnly,
    /// Changes happen at once.
    Off,
}

/// A table row after the policy has been applied.
pub type Motion = Spec;

impl Policy {
    pub fn apply(self, spec: Spec) -> Motion {
        match self {
            Policy::Full => spec,
            Policy::FadesOnly => Spec {
                duration: if spec.fade {
                    spec.duration
                } else {
                    Duration::ZERO
                },
                scale: 1.0,
                rise: 0.0,
                ..spec
            },
            Policy::Off => Spec {
                duration: Duration::ZERO,
                scale: 1.0,
                rise: 0.0,
                ..spec
            },
        }
    }

    /// Parses `full`, `fades` or `off`.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "full" => Some(Self::Full),
            "fades" => Some(Self::FadesOnly),
            "off" => Some(Self::Off),
            _ => None,
        }
    }
}
