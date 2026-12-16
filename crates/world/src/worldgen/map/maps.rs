//! [`Maps`]: the one value that makes the maps of a seed and answers questions
//! about the land from them (§12, #350 part 2). The game reaches it through
//! `WorldGen::maps`.
//!
//! Held by an `Arc` in `WorldGen`, shared by every clone of it and by every
//! thread.

use std::sync::Arc;

use super::land::LandField;
use super::steepness::PlainSteepness;

/// The steepness of the land the maps are made with. #351 changes this one line
/// (and `steepness.rs`) when ranges land.
pub type Steep = PlainSteepness;

/// The maps of one seed: its steepness, its land field and (next commits) the
/// cache of regions.
pub struct Maps {
    seed: u64,
    steep: Steep,
    land: LandField,
}

impl Maps {
    pub fn new(seed: u64) -> Arc<Self> {
        Arc::new(Self {
            seed,
            steep: Steep::new(seed),
            land: LandField::new(seed),
        })
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    pub fn steepness(&self) -> &Steep {
        &self.steep
    }

    pub fn land(&self) -> &LandField {
        &self.land
    }
}

impl std::fmt::Debug for Maps {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Maps(seed {})", self.seed)
    }
}
