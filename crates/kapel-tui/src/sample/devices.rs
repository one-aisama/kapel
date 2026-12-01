//! Sample data of the devices.

use super::Sample;
use crate::data::devices::DeviceSource;

/// Sample state of the devices.
#[derive(Default)]
pub struct State {}

impl DeviceSource for Sample {}
