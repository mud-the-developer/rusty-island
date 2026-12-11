//! Wi-Fi for the control center (milestone 4, W2 owns this file): NetworkManager on the system bus — scan, the list
//! of access points (strongest per SSID; saved, secured, 802.1X), activate a saved connection, and
//! `AddAndActivateConnection` with the PSK from the password prompt in the settings, never on an argv (V9). 802.1X
//! networks open `nm-connection-editor` if installed, else `nmtui` in kitty. Hidden SSIDs are out.
