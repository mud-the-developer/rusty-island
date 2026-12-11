//! Power profiles for the control center and the launcher (milestone 4, W2 owns this file):
//! `org.freedesktop.UPower.PowerProfiles` (served by tuned-ppd): the `Profiles` and `ActiveProfile` properties (V8).

use island_core::control::Profile;

/// Sets `ActiveProfile` to `p` on the system bus `sys`, off the main thread.
pub(super) fn set(sys: Option<zbus::blocking::Connection>, p: Profile) {
    // contract stub (W2)
    let _ = (sys, p);
}
