mod clap;
mod cli_app;
mod handle;
mod history;
#[cfg(feature = "mcp-server")]
mod mcp;
#[cfg(feature = "scripting")]
mod plugin;
mod sync;
#[cfg(feature = "self-update")]
mod update;

// Source builds have no bspot release channel. Never replace them with upstream binaries.
#[cfg(feature = "self-update")]
pub(crate) const RELEASE_UPDATES_ENABLED: bool = false;
mod util;

pub use self::clap::{list_subcommand, play_subcommand, playback_subcommand, search_subcommand};
pub use self::history::{handle_history_matches, history_subcommand};
#[cfg(feature = "mcp-server")]
pub use self::mcp::mcp_subcommand;
#[cfg(feature = "scripting")]
pub use self::plugin::{handle_plugin_command, plugin_subcommand};
pub use self::sync::{sync_args, sync_subcommand};
use cli_app::CliApp;
pub use handle::handle_matches;
#[cfg(feature = "self-update")]
pub use update::{check_for_update, install_update_silent, UpdateOutcome};
