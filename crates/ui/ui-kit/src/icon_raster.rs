//! The icons of the window, rasterized at the size of the device.
//!
//! GPUI rasterizes an SVG at twice its logical size and leaves the shrinking to the GPU. At
//! 125% a 16 px icon is then a 32 px picture drawn into 20 device pixels, and every line of it
//! is blurred by the sampling. An icon here is rendered at its logical size times the scale
//! factor of the window, rounded to a whole pixel, so the GPU draws it one to one. The raster
//! of a file at a width is kept, so the sprite atlas holds one copy of it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::*;

thread_local! {
    /// The rasters the window draws, on the thread that runs the UI.
    static RASTERS: RefCell<IconRasters> = RefCell::new(IconRasters::default());
}

/// The source of an icon `size` logical pixels wide, read from the file `path`. The window
/// renders it again at the size of the device whenever it draws the icon, so a change of the
/// scale factor takes effect at the next frame.
pub(crate) fn icon_source(path: SharedString, size: f32) -> ImageSource {
    ImageSource::Custom(Arc::new(move |window: &mut Window, cx: &mut App| {
        let width = device_width(size, window.scale_factor());
        Some(icon_image(&path, width, cx))
    }))
}

/// The width of an icon in device pixels: its logical width times the scale factor of the
/// window, rounded to a whole pixel and never less than one.
pub(crate) fn device_width(logical: f32, scale_factor: f32) -> i32 {
    (logical * scale_factor).round().max(1.) as i32
}

/// The raster of `path` at `width` device pixels: from the cache, or rendered from the assets
/// the first time.
fn icon_image(
    path: &SharedString,
    width: i32,
    cx: &App,
) -> Result<Arc<RenderImage>, ImageCacheError> {
    RASTERS.with(|rasters| {
        rasters
            .borrow_mut()
            .get_or_render(path, width, || render_asset(path, width, cx))
    })
}

/// Renders the file `path` of the assets of the application at `width` device pixels.
fn render_asset(
    path: &SharedString,
    width: i32,
    cx: &App,
) -> Result<Arc<RenderImage>, ImageCacheError> {
    let Some(bytes) = cx.asset_source().load(path)? else {
        return Err(ImageCacheError::Asset(
            format!("{path} is not in the assets").into(),
        ));
    };
    render_icon(&cx.svg_renderer(), &bytes, width)
}

/// Rasterizes the SVG `bytes` into a square of `width` device pixels, with the colours of the
/// file. The icons of the sets are square, so the file fills the square.
pub(crate) fn render_icon(
    svg: &SvgRenderer,
    bytes: &[u8],
    width: i32,
) -> Result<Arc<RenderImage>, ImageCacheError> {
    let tree = svg.parse_svg(bytes)?;
    let side = DevicePixels(width);
    svg.render_parsed(&tree, SvgSize::ExactSize(Size::new(side, side)))
        .map_err(ImageCacheError::from)
}

/// The rasters of the icons by file and width. A failure is kept as well, so that a file which
/// does not render is not parsed again on every frame.
#[derive(Default)]
pub(crate) struct IconRasters {
    rasters: HashMap<(SharedString, i32), Result<Arc<RenderImage>, ImageCacheError>>,
}

impl IconRasters {
    /// The raster of `path` at `width`. `render` runs only when the cache has no answer for it.
    pub(crate) fn get_or_render(
        &mut self,
        path: &SharedString,
        width: i32,
        render: impl FnOnce() -> Result<Arc<RenderImage>, ImageCacheError>,
    ) -> Result<Arc<RenderImage>, ImageCacheError> {
        self.rasters
            .entry((path.clone(), width))
            .or_insert_with(render)
            .clone()
    }
}
