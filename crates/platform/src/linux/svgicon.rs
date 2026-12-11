//! SVG icons through resvg (no text, raster images or svgz): theme icons, `scalable/apps/*.svg`, tray icons.
//! `-symbolic` icons are recoloured to the bar's text colour.

use island_core::Icon;
use std::path::Path;

use resvg as _; // contract stub: C2 renders with it

/// The SVG file at `path` rendered to fit `max` px (≤ 128), premultiplied; None when it is not a regular file of at
/// most 1 MiB or does not parse. Called by [`super::icons`] for `.svg` paths; cached there.
#[must_use]
pub fn load(path: &Path, max: u32) -> Option<Icon> {
    let _ = (path, max); // contract stub: C2
    None
}
