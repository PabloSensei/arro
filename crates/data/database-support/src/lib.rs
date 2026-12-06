//! What the Database window needs from the drivers of a connection, for a product that
//! has no project: the artifact of each product, its versions, the download of the jar
//! with its checksum, and the helper that talks to the database.
//!
//! Nothing here touches the window. Every call that reaches the network or the disk blocks
//! its thread, so the window runs it in the background. A jar is written next to its final
//! name and moved into place only after its checksum matches, so a failure never leaves a
//! file the helper would load.

mod drivers;
mod standalone;
mod vendors;

pub use drivers::{download, installed, packages, versions};
pub use standalone::{
    JDK_DOWNLOAD_LABEL, JDK_FOUND_TITLE, JDK_MISSING_DETAIL, JDK_MISSING_TITLE, StandaloneSupport,
    find_jdk, jdk_download_url,
};
pub use vendors::vendors;
