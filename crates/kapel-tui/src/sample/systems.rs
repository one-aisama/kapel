//! Sample data of the Systems page.

use super::Sample;
use crate::data::systems::SystemsSource;

/// Sample state of the Systems page.
#[derive(Default)]
pub struct State {}

impl SystemsSource for Sample {}
