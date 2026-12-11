//! One surface of the host (the island, the bar, the dock, the tray menu): its scale (R3: the fractional scale and a
//! viewport, else the integer buffer scale), its size, its buffers from the shared pool, its input region and its
//! frame callback. The role (layer surface, popup) stays with the owner, which sizes it when [`Surface::fit`] says.

use super::{
    App, Own,
    scale::{self, Map, Scale120},
};
use smithay_client_toolkit::{
    compositor::{CompositorState, FrameCallbackData, Region},
    shm::slot::{Buffer, SlotPool},
};
use wayland_client::{
    QueueHandle,
    protocol::{wl_shm, wl_surface::WlSurface},
};
use wayland_protocols::wp::{
    fractional_scale::v1::client::{wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1, wp_fractional_scale_v1::WpFractionalScaleV1},
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};

pub(super) struct Surface {
    wl: WlSurface,
    fractional: Option<(WpFractionalScaleV1, WpViewport)>,
    /// The compositor's scale for this surface; 120 × the buffer scale without fractional scaling.
    pub scale120: Scale120,
    /// The surface and buffer sizes last set (zero before the first).
    pub map: Map,
    /// The frame's buffers: one the compositor may still read, one to draw into.
    buffers: Vec<Buffer>,
    /// The input region last set, in logical px (the outer None: never set, the whole surface).
    region: Option<Option<(i32, i32, i32, i32)>>,
    pub configured: bool,
    /// A frame callback is on its way: the next frame draws then.
    pub frame_pending: bool,
    /// The last frame callback's time (ms), while something moves.
    pub last_time: Option<u32>,
}

impl Surface {
    /// The state for `wl`, at `scale120` until the compositor says better.
    pub fn new(wl: &WlSurface, fractional: Option<&(WpFractionalScaleManagerV1, WpViewporter)>, scale120: Scale120, qh: &QueueHandle<App>) -> Self {
        Self {
            wl: wl.clone(),
            fractional: fractional.map(|(f, v)| (f.get_fractional_scale(wl, qh, Own), v.get_viewport(wl, qh, Own))),
            scale120,
            map: Map::default(),
            buffers: Vec::new(),
            region: None,
            configured: false,
            frame_pending: false,
            last_time: None,
        }
    }

    pub fn is(&self, wl: &WlSurface) -> bool {
        self.wl == *wl
    }

    /// Whether `f` is this surface's fractional scale object.
    pub fn scaled_by(&self, f: &WpFractionalScaleV1) -> bool {
        self.fractional.as_ref().is_some_and(|(p, _)| p == f)
    }

    /// Whether the scale comes from the integer `scale_factor_changed` (no fractional scale).
    pub fn integer(&self) -> bool {
        self.fractional.is_none()
    }

    /// Takes `map` as the surface's size: the viewport's destination, or the integer buffer scale. True when the
    /// logical size changed (a layer surface then asks for it).
    pub fn fit(&mut self, map: Map) -> bool {
        if map == self.map {
            return false;
        }
        let resized = map.logical != self.map.logical;
        match &self.fractional {
            Some((_, viewport)) => viewport.set_destination(map.logical.0 as i32, map.logical.1 as i32),
            None => self.wl.set_buffer_scale((self.scale120 / 120) as i32),
        }
        self.map = map;
        resized
    }

    /// Sets the input region (logical px; None: nothing takes input) for the next commit, when it changed.
    pub fn set_input(&mut self, compositor: &CompositorState, region: Option<(i32, i32, i32, i32)>) {
        if self.region != Some(region)
            && let Ok(r) = Region::new(compositor)
        {
            if let Some((x, y, w, h)) = region {
                r.add(x, y, w, h);
            }
            self.wl.set_input_region(Some(r.wl_region()));
            self.region = Some(region);
        }
    }

    /// Copies a premultiplied RGBA canvas `cw` px wide into a buffer of the surface's map and commits it. `moving`:
    /// ask for the next frame.
    pub fn present(&mut self, pool: &mut SlotPool, qh: &QueueHandle<App>, pixels: &[u8], cw: usize, moving: bool) {
        let (bw, bh) = (self.map.buffer.0 as i32, self.map.buffer.1 as i32);
        self.buffers.retain(|b| b.stride() == bw * 4 && b.height() == bh);
        let free = self.buffers.iter().position(|b| b.canvas(pool).is_some());
        let buffer = match free {
            Some(i) => &self.buffers[i],
            None => match pool.create_buffer(bw, bh, bw * 4, wl_shm::Format::Argb8888) {
                Ok((b, _)) => {
                    if self.buffers.len() >= 2 {
                        self.buffers.remove(0); // held by the compositor for long: it goes once released
                    }
                    self.buffers.push(b);
                    &self.buffers[self.buffers.len() - 1]
                }
                Err(e) => {
                    eprintln!("rusty-island: no buffer for a frame: {e}");
                    return;
                }
            },
        };
        let Some(canvas) = buffer.canvas(pool) else { return };
        scale::blit(canvas, bw as usize, pixels, cw);
        self.wl.damage_buffer(0, 0, bw, bh);
        if moving {
            self.wl.frame(qh, FrameCallbackData(self.wl.clone()));
        } else {
            self.last_time = None;
        }
        self.frame_pending = moving;
        if buffer.attach_to(&self.wl).is_ok() {
            self.wl.commit();
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        if let Some((fractional, viewport)) = self.fractional.take() {
            fractional.destroy();
            viewport.destroy();
        }
    }
}
