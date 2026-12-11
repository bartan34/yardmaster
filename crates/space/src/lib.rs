//! What development left on this disk: Reclaim's catalog of dev data (package caches,
//! Xcode and simulators, Android, toolchains, test browsers, editor caches, local AI
//! models, container disks, project build output, old installers in Downloads), its sizes, and safe cleanup into the system Trash.
//!
//! [`catalog`] resolves the targets for a machine ([`Env`]), [`scan`] splits their
//! folders into items and measures them in parallel, and [`disk`] reports the volume
//! holding the home folder. [`clean`] is the only way an item leaves: a dry run
//! ([`plan_clean`]), then [`clean_safely`], which checks every item again ([`busy`])
//! and moves it through [`trash`], the only mover, which records each move so it can
//! be put back.

pub mod busy;
pub mod catalog;
pub mod clean;
pub mod disk;
pub mod env;
pub mod history;
pub mod model;
pub mod projects;
pub mod scan;
pub mod size;
pub mod snapshot;
pub mod spotlight;
pub mod trash;

pub use catalog::catalog;
pub use clean::{
    clean_safely, plan_clean, plan_clean_confirmed, plan_clean_with_threads, CleanFailure,
    CleanItem, CleanPlan, CleanRefusal, CleanRefused, CleanReport, Cleaned, Pick, Selection,
};
pub use env::{Env, Os};
pub use model::{
    Class, Disk, Group, Handoff, Item, ItemSpec, Measure, SpaceReport, Target, TargetReport, Unit,
};
pub use scan::{scan, ScanOptions};
pub use trash::{
    BatchWriter, ItemState, Moved, RestoreReport, Trash, TrashBatch, TrashedItem, TrashedPath,
};
