//! Sample data of the work area.

use super::Sample;
use crate::data::work::WorkSource;

/// Sample state of the work area.
#[derive(Default)]
pub struct State {}

impl WorkSource for Sample {}
