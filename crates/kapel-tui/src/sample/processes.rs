//! Sample data of the Processes page.

use super::Sample;
use crate::data::processes::ProcessSource;

/// Sample state of the Processes page.
#[derive(Default)]
pub struct State {}

impl ProcessSource for Sample {}
