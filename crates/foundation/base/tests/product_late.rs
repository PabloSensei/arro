//! A late name must not change the folders of a program that has read them: the first read
//! keeps the default, and the call that comes after it panics. This test has a process of
//! its own, so the read below is the first one.

use base::app::{product_folder, set_product};

#[test]
fn a_name_set_after_the_first_read_is_refused() {
    assert_eq!(product_folder(), "Arro");

    let late = std::panic::catch_unwind(|| set_product("Arro Data", "Arro Data"));

    assert!(late.is_err(), "a late name was accepted");
    assert_eq!(product_folder(), "Arro");
}
