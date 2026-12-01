//! Sample data of the new project steps.

use super::Sample;
use crate::data::newproject::NewProjectSource;

/// Sample state of the new project steps.
#[derive(Default)]
pub struct State {}

impl NewProjectSource for Sample {}
