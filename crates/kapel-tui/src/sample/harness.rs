//! Sample data of the harness.

use super::Sample;
use crate::data::harness::HarnessSource;

/// Sample state of the harness.
#[derive(Default)]
pub struct State {}

impl HarnessSource for Sample {}
