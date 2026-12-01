//! RSVR Setup's logic, with no window, network or registry in it: the
//! three apps, release lists and their allow-list, versions, the SteamVR
//! manifest and config editing, the install / uninstall plans (all
//! tested against temp folders) and, for Linux, where things are (XDG,
//! SteamVR's config). Windows and Linux share all of it: the platform is a
//! value passed in, so both are tested on either.

pub mod apps;
pub mod existing;
pub mod install;
pub mod release;
pub mod steamvr;
pub mod version;
pub mod xdg;

pub use apps::{App, ALL};
pub use version::Version;
