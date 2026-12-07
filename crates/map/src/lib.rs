//! Local map server and embedded frontend.
//!
//! [`serve`] runs an offline HTTP server over a graph. The frontend is built once and embedded;
//! the JSON endpoints return only the level on screen, so the graph can be any size.

mod arrows;
mod assets;
mod error;
mod http;
mod labels;
mod level;
mod node;
mod node_id;
mod search;
mod server;

use std::net::SocketAddr;
use std::path::Path;

pub use error::{Error, Result};
pub use server::{MapServer, MapStarter};

/// Serves the map of the graph in `store_path` (a `.cartograph/` directory) on `bind` until the
/// process is stopped; the Map button calls `start`.
pub fn serve(store_path: &Path, bind: SocketAddr, start: MapStarter) -> Result<()> {
    MapServer::bind(store_path, bind, start)?.run()
}
