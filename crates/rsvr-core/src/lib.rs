//! RSVR Setup's logic, with no window, network or registry in it: the
//! three apps, release lists and their allow-list, versions, the SteamVR
//! manifest and config editing, and the install / uninstall plans (all
//! tested against temp folders).

pub mod apps;
pub mod existing;
pub mod install;
pub mod release;
pub mod steamvr;
pub mod version;

pub use apps::{App, ALL};
pub use version::Version;
