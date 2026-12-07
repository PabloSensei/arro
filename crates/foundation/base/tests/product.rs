//! The name of the product is set once per process, so this test has a process of its own:
//! no other test of this file reads the folders before it names the product.

use std::path::Path;

use base::app::{cache_folder, folder, folder_under, product_folder, product_title, set_product};

#[test]
fn a_named_product_gets_its_own_folders() {
    set_product("Arro Data", "Arro Data");

    assert_eq!(product_folder(), "Arro Data");
    assert_eq!(product_title(), "Arro Data");
    assert!(
        folder("APPDATA").ends_with("Arro Data"),
        "{:?}",
        folder("APPDATA")
    );
    assert!(folder("LOCALAPPDATA").ends_with("Arro Data"));
    assert!(cache_folder().ends_with("Arro Data"));
    assert_eq!(
        folder_under(Path::new("profile")),
        Path::new("profile").join("Arro Data")
    );
}
