//! DX7-style FM synthesis engine.
//!
//! The architecture follows the Yamaha DX7: six operators per voice, a
//! selectable 32-algorithm modulation routing matrix, self-feedback on the
//! feedback operator, a 4-segment envelope generator per operator, an LFO
//! with pitch/amplitude modulation and delay, and 16-voice polyphony.

pub mod algorithm;
pub mod bank;
pub mod fx;
pub mod operator;
pub mod patch;

pub use algorithm::{Algorithm, ALGORITHMS};
pub use bank::{factory_bank, load_bank, write_bank, GROUPS};
pub use patch::{Patch, OperatorPatch, PRESETS, preset_names};