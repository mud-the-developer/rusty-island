//! Bluetooth for the control center (milestone 4, W2 owns this file): BlueZ on its own system-bus connection, off the
//! main thread with a 30 s timeout (V8): the adapter's power (rfkill-blocked is its own state), paired devices and
//! their Connect / Disconnect. Pairing is out: "pair…" runs `blueman-manager` if installed, else `bluetoothctl` in
//! kitty.
