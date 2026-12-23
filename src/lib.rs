//! Everything the launcher does, without its looks: `engine` is the entrance, `src/ui` the only user.

pub mod archive;
pub mod catalog;
pub mod engine;
pub mod github;
pub mod launch;
pub mod online;
pub mod releases;
pub mod store;

/// The account that owns every game, and the launcher.
pub const OWNER: &str = "PNRxA";
/// The launcher's own repository and program have the name of this package.
pub const REPO: &str = env!("CARGO_PKG_NAME");
pub const NAME: &str = "Lily Launcher";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
