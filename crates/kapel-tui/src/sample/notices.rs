//! Sample data of the Notifications window.

use super::Sample;
use crate::data::notices::NoticeSource;

/// Sample state of the Notifications window.
#[derive(Default)]
pub struct State {}

impl NoticeSource for Sample {}
