//! The rasters of the icons at the size of the device: `icon_raster`, without a window.

use std::sync::Arc;

// Named imports only: the glob of `gpui_kit` brings GPUI's `test` macro, which shadows `#[test]`.
use gpui_kit::{DevicePixels, ImageCacheError, SharedString, Size, SvgRenderer};

use crate::icon_raster::{IconRasters, device_width, render_icon};

/// A square with one red shape, to read the colour of a raster back.
const RED_SQUARE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16"><rect width="16" height="16" fill="#ff0000"/></svg>"##;

/// The checkbox mark, an icon of the bundled set.
const CHECK: &str = "icons/general/check.svg";

fn renderer() -> SvgRenderer {
    SvgRenderer::new(Arc::new(crate::Assets))
}

#[test]
fn the_width_in_device_pixels_follows_the_scale_factor() {
    assert_eq!(device_width(16., 1.), 16);
    assert_eq!(device_width(16., 1.25), 20);
    assert_eq!(device_width(16., 1.5), 24);
    assert_eq!(device_width(16., 2.), 32);
    // A width that is no whole number of device pixels rounds to the nearest one.
    assert_eq!(device_width(10., 1.2), 12);
    assert_eq!(device_width(10., 1.25), 13);
    assert_eq!(device_width(0.2, 1.), 1);
}

#[test]
fn an_icon_is_rasterized_at_its_device_size() {
    let bytes = crate::embedded::embedded_asset(CHECK).expect("the checkbox icon is bundled");
    for (scale_factor, expected) in [(1., 16), (1.25, 20), (1.5, 24)] {
        let width = device_width(16., scale_factor);
        let image = render_icon(&renderer(), &bytes, width).expect("the icon renders");
        assert_eq!(
            image.size(0),
            Size::new(DevicePixels(expected), DevicePixels(expected))
        );
    }
}

#[test]
fn a_coloured_icon_keeps_its_colours() {
    let image = render_icon(&renderer(), RED_SQUARE, 2).expect("the square renders");
    // The raster is BGRA: a red pixel has no blue and no green, and it is opaque.
    let bytes = image.as_bytes(0).expect("the first frame has bytes");
    assert_eq!(&bytes[..4], &[0, 0, 255, 255]);
}

#[test]
fn a_raster_is_served_from_the_cache_without_rendering_again() {
    let bytes = crate::embedded::embedded_asset(CHECK).expect("the checkbox icon is bundled");
    let path = SharedString::from(CHECK);
    let mut rasters = IconRasters::default();
    let mut renders = 0;
    let first = rasters
        .get_or_render(&path, 20, || {
            renders += 1;
            render_icon(&renderer(), &bytes, 20)
        })
        .expect("the icon renders");
    let again = rasters
        .get_or_render(&path, 20, || {
            renders += 1;
            render_icon(&renderer(), &bytes, 20)
        })
        .expect("the icon renders");
    assert!(Arc::ptr_eq(&first, &again));
    assert_eq!(renders, 1);

    // Another width is another raster, not the one of the first width.
    let wider = rasters
        .get_or_render(&path, 24, || render_icon(&renderer(), &bytes, 24))
        .expect("the icon renders");
    assert!(!Arc::ptr_eq(&first, &wider));
    assert_eq!(wider.size(0), Size::new(DevicePixels(24), DevicePixels(24)));
}

#[test]
fn a_file_that_does_not_load_is_remembered_as_failed() {
    let path = SharedString::from("icons/missing.svg");
    let mut rasters = IconRasters::default();
    let mut renders = 0;
    for _ in 0..2 {
        let result = rasters.get_or_render(&path, 16, || {
            renders += 1;
            Err(ImageCacheError::Asset(
                "icons/missing.svg is not in the assets".into(),
            ))
        });
        assert!(matches!(result, Err(ImageCacheError::Asset(_))));
    }
    assert_eq!(renders, 1);
}

#[test]
fn a_broken_file_does_not_render() {
    assert!(render_icon(&renderer(), b"not an svg", 16).is_err());
}
