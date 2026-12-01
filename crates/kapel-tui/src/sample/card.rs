//! Sample data of the project card.

use super::Sample;
use crate::data::card::CardSource;

/// Sample state of the project card.
#[derive(Default)]
pub struct State {}

impl CardSource for Sample {}
