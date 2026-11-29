//! The metrics of the editor text: a column and a line of the default font, as the editor
//! draws them on a display at 125%.

use crate::style::{line_height_at, line_height_for, snapped_font_size};

/// The width of a character of JetBrains Mono in physical pixels: 0.6 of the em, shaped at
/// the snapped size and scaled.
fn column_width(size: f32, scale: f32) -> f32 {
    0.6 * snapped_font_size(size, scale) * scale
}

#[test]
fn the_default_font_at_125_percent_has_ten_pixel_columns_and_26_to_27_pixel_lines() {
    let scale = 1.25;
    let width = column_width(13., scale);
    assert!(
        (width - 10.).abs() <= 0.3,
        "a column of size 13 is {width} physical pixels"
    );
    let step = line_height_for(13., 1.2) * scale;
    assert!(
        (26. ..=27.).contains(&step),
        "a line at spacing 1.2 is {step} physical pixels"
    );
}

#[test]
fn a_column_is_a_whole_number_of_pixels_at_every_common_scale() {
    for scale in [1., 1.25, 1.5, 1.75, 2.] {
        let width = column_width(13., scale);
        assert!(
            (width - width.round()).abs() < 1e-3,
            "at scale {scale} a column is {width} pixels"
        );
    }
}

#[test]
fn a_display_of_115_dpi_has_the_columns_of_125_percent() {
    // 115 DPI is a scale of 1.198: the columns are those of 125%, as in the IDE.
    let scale = 115. / 96.;
    assert_eq!(column_width(13., scale).round(), 10.);
    assert!((column_width(13., scale) - 10.).abs() < 0.01);
}

#[test]
fn line_spacing_one_is_the_height_of_the_font() {
    assert_eq!(line_height_for(13., 1.), 17.);
    assert_eq!(line_height_for(13., 2.), 34.);
}

#[test]
fn a_line_is_a_whole_number_of_device_pixels_at_every_common_scale() {
    for scale in [1., 115. / 96., 1.25, 1.5, 2.] {
        let device = line_height_at(13., 1.2, scale) * scale;
        assert!(
            (device - device.round()).abs() < 1e-3,
            "at scale {scale} a line is {device} device pixels"
        );
    }
}

#[test]
fn a_line_is_26_device_pixels_at_115_dpi_and_at_125_percent() {
    for scale in [115. / 96., 1.25] {
        let device = line_height_at(13., 1.2, scale) * scale;
        assert!(
            (device - 26.).abs() < 1e-3,
            "at scale {scale} a line is {device} device pixels"
        );
    }
}

#[test]
fn a_line_is_21_pixels_at_100_percent_and_whole_at_150_and_200() {
    assert_eq!(line_height_at(13., 1.2, 1.), 21.);
    assert!((line_height_at(13., 1.2, 1.5) * 1.5 - 31.).abs() < 1e-3);
    assert!((line_height_at(13., 1.2, 2.) * 2. - 41.).abs() < 1e-3);
}

#[test]
fn at_100_percent_the_height_is_the_one_of_line_height_for() {
    for spacing in [1., 1.2, 1.5, 2.] {
        assert_eq!(
            line_height_at(13., spacing, 1.),
            line_height_for(13., spacing)
        );
    }
}
