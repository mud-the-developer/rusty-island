//! The control center's state (milestone 4, W2 owns this file): Wi-Fi networks, Bluetooth, the brightness and volume
//! sliders, power profiles, do not disturb, lock. The panel is drawn by `island_draw::draw_control` and run by the
//! Linux backend's `linux/control.rs`.
//!
//! Frozen for the other slices: [`Profile`] (the launcher's power-mode commands carry it) and its methods. Everything
//! else here is W2's to shape. Do not disturb itself is the island's state (`AppState::dnd`, set through
//! `AppEvent::SetDnd`); the control center reads and toggles it.

/// A power profile of `org.freedesktop.UPower.PowerProfiles` (served by tuned-ppd).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Profile {
    PowerSaver,
    Balanced,
    Performance,
}

impl Profile {
    pub const ALL: [Self; 3] = [Self::PowerSaver, Self::Balanced, Self::Performance];

    /// The profile's name on the bus ("power-saver", "balanced", "performance").
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::PowerSaver => "power-saver",
            Self::Balanced => "balanced",
            Self::Performance => "performance",
        }
    }

    /// The profile named `id` on the bus.
    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.id() == id)
    }
}

/// What the control center shows. W2 fills it (networks, devices, profiles, slider values).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ControlState {
    // contract stub (W2): fields are W2's
}
