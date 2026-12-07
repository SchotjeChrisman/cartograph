use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use graph::{GraphDir, Reader};
use map::MapStarter;

use crate::Result;
use crate::args::AgentChoice;
use crate::commands::describe::start_in_background;

/// Serves the map until the process is interrupted.
pub fn run(root: &Path, bind: SocketAddr) -> Result<()> {
    let dir = GraphDir::of_root(root);
    Reader::open(&dir)?;
    eprintln!(
        "cartograph map: serving {} on http://{bind}",
        root.display()
    );
    map::serve(dir.path(), bind, map_button(root.to_path_buf()))?;
    Ok(())
}

/// The Map button starts the same detached run as `describe --background`, without the cooldown.
fn map_button(root: PathBuf) -> MapStarter {
    Arc::new(move || {
        let dir = GraphDir::of_root(&root);
        let child = start_in_background(&root, &dir, AgentChoice::Claude, false)
            .map_err(|error| error.to_string())?;
        // The server outlives the run, so it reaps the child itself.
        if let Some(mut child) = child {
            std::thread::spawn(move || child.wait());
        }
        Ok(())
    })
}
