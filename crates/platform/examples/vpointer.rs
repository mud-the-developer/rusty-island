//! A virtual pointer for testing the island in a live session (wlroots' `zwlr_virtual_pointer_v1`, which niri has):
//! lands exactly where it is told, unlike relative moves that go through pointer acceleration.
//!
//! `cargo run -p island-platform --example vpointer -- move <x> <y> <width> <height>` puts the pointer at (x, y) of
//! a `width` × `height` area spread over the first output (its logical size: logical px); `click [left|right]`
//! presses and releases a button where the pointer is; `wheel <up|down> [steps]` turns a wheel; `drag <x1> <y1> <x2>
//! <y2> <width> <height>` presses at (x1, y1), moves to (x2, y2) and releases there.

#[cfg(target_os = "linux")]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = wayland::run(&args) {
        eprintln!("vpointer: {e}");
        std::process::exit(1);
    }
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("vpointer drives a Wayland compositor: Linux only");
}

#[cfg(target_os = "linux")]
mod wayland {
    use wayland_client::{
        Connection, Dispatch, Proxy, QueueHandle, delegate_noop,
        globals::{GlobalListContents, registry_queue_init},
        protocol::{
            wl_output::WlOutput,
            wl_pointer::{Axis, AxisSource, ButtonState},
            wl_registry::WlRegistry,
            wl_seat::WlSeat,
        },
    };
    use wayland_protocols_wlr::virtual_pointer::v1::client::{
        zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1, zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
    };

    const BTN_LEFT: u32 = 0x110;
    const BTN_RIGHT: u32 = 0x111;

    struct State;

    impl Dispatch<WlRegistry, GlobalListContents> for State {
        fn event(_: &mut Self, _: &WlRegistry, _: <WlRegistry as Proxy>::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
    }

    delegate_noop!(State: ignore WlSeat);
    delegate_noop!(State: ignore WlOutput);
    delegate_noop!(State: ZwlrVirtualPointerManagerV1);
    delegate_noop!(State: ZwlrVirtualPointerV1);

    fn num<T: std::str::FromStr>(s: Option<&String>, what: &str) -> Result<T, String> {
        s.and_then(|s| s.parse().ok()).ok_or_else(|| format!("{what}: a number"))
    }

    pub fn run(args: &[String]) -> Result<(), String> {
        let conn = Connection::connect_to_env().map_err(|e| e.to_string())?;
        let (globals, mut queue) = registry_queue_init::<State>(&conn).map_err(|e| e.to_string())?;
        let qh = queue.handle();
        let seat: WlSeat = globals.bind(&qh, 1..=1, ()).map_err(|e| format!("wl_seat: {e}"))?;
        let manager: ZwlrVirtualPointerManagerV1 = globals.bind(&qh, 1..=2, ()).map_err(|e| format!("zwlr_virtual_pointer_manager_v1: {e}"))?;
        let output: Option<WlOutput> = globals.bind(&qh, 1..=1, ()).ok();
        let p = match &output {
            Some(o) if manager.version() >= 2 => manager.create_virtual_pointer_with_output(Some(&seat), Some(o), &qh, ()),
            _ => manager.create_virtual_pointer(Some(&seat), &qh, ()),
        };
        let time = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_millis() as u32);
        match args.first().map(String::as_str) {
            Some("move") => {
                let [x, y, w, h] = [1, 2, 3, 4].map(|i| num::<u32>(args.get(i), "move <x> <y> <width> <height>"));
                p.motion_absolute(time, x?, y?, w?, h?);
                p.frame();
            }
            Some("click") => {
                let button = match args.get(1).map(String::as_str) {
                    None | Some("left") => BTN_LEFT,
                    Some("right") => BTN_RIGHT,
                    Some(other) => return Err(format!("click {other}: left or right")),
                };
                p.button(time, button, ButtonState::Pressed);
                p.frame();
                p.button(time + 1, button, ButtonState::Released);
                p.frame();
            }
            Some("wheel") => {
                let sign = match args.get(1).map(String::as_str) {
                    Some("up") => -1,
                    Some("down") => 1,
                    _ => return Err("wheel <up|down> [steps]".into()),
                };
                let steps = args.get(2).map_or(Ok(1), |_| num::<i32>(args.get(2), "steps"))?;
                for i in 0..steps {
                    p.axis_source(AxisSource::Wheel);
                    p.axis_discrete(time + i as u32, Axis::VerticalScroll, f64::from(15 * sign), sign);
                    p.frame();
                }
            }
            Some("drag") => {
                // drag <x1> <y1> <x2> <y2> <width> <height>: press at the start, move there in 20 steps (16 ms apart,
                // so the client sees a real motion), release at the end
                let usage = "drag <x1> <y1> <x2> <y2> <width> <height>";
                let [x1, y1, x2, y2, w, h] = [1, 2, 3, 4, 5, 6].map(|i| num::<u32>(args.get(i), usage));
                let (x1, y1, x2, y2, w, h) = (x1?, y1?, x2?, y2?, w?, h?);
                let at = |i: u32, a: u32, b: u32| (i64::from(a) + (i64::from(b) - i64::from(a)) * i64::from(i) / 20) as u32;
                p.motion_absolute(time, x1, y1, w, h);
                p.frame();
                p.button(time, BTN_LEFT, ButtonState::Pressed);
                p.frame();
                for i in 1..=20 {
                    queue.roundtrip(&mut State).map_err(|e| e.to_string())?;
                    std::thread::sleep(std::time::Duration::from_millis(16));
                    p.motion_absolute(time + i * 16, at(i, x1, x2), at(i, y1, y2), w, h);
                    p.frame();
                }
                queue.roundtrip(&mut State).map_err(|e| e.to_string())?;
                std::thread::sleep(std::time::Duration::from_millis(100));
                p.button(time + 500, BTN_LEFT, ButtonState::Released);
                p.frame();
            }
            _ => return Err("move <x> <y> <width> <height> | click [left|right] | wheel <up|down> [steps] | drag <x1> <y1> <x2> <y2> <width> <height>".into()),
        }
        p.destroy();
        queue.roundtrip(&mut State).map_err(|e| e.to_string())?;
        Ok(())
    }
}
