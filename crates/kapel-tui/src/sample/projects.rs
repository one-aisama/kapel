//! Sample data of the list of projects.

use super::Sample;
use crate::data::projects::ProjectsSource;

/// Sample state of the list of projects.
#[derive(Default)]
pub struct State {}

impl ProjectsSource for Sample {}
