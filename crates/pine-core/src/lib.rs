//! Pine core: Sylva, Twitch, Kick and YouTube clients with no GUI dependencies,
//! so they can be unit tested and reused by any front end.

pub mod activity;
pub mod error;
pub mod kick;
pub mod oauth;
pub mod platform;
pub mod public;
pub mod sr;
pub mod sylva;
pub mod twitch;
pub mod youtube;

pub use activity::{Activity, ActivityKind};
pub use error::{Error, Result};
pub use platform::{Platform, PlatformStatus};

#[cfg(test)]
pub(crate) mod testutil;
