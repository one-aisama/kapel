//! Sample data of the Sessions page.

use super::Sample;
use crate::data::sessions::SessionsSource;

/// Sample state of the Sessions page.
#[derive(Default)]
pub struct State {}

impl SessionsSource for Sample {}
