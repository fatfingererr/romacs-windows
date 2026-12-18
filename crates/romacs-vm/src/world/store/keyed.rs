//! A world's key as this process makes it, with nothing done to its store.
use super::{World, store_path, world_key};
use std::path::Path;

impl World {
    /// RECIPE's world in STORE as this executable, its libraries and RECIPE
    /// key it, with nothing made, changed, locked or written in STORE: the
    /// executable's digest is read from the store's cache, or made again.
    /// What a worker compares with its spawner's key before it reads the
    /// world (`World::restore_only`), whatever the store lets it write.
    ///
    /// # Errors
    ///
    /// Why no key can be made: no directory to resolve STORE against, an
    /// executable that cannot be read, or a library that cannot be identified.
    pub fn keyed(store: &Path, recipe: Vec<String>) -> std::io::Result<World> {
        let store = store_path(store)?;
        let key = world_key(&store, &recipe, false)?;
        Ok(World { store, key, recipe })
    }
}
