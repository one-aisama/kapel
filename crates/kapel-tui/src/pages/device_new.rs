//! The state of the new device form.

/// The fields of the new device form.
#[derive(Default)]
pub struct DeviceForm {
    pub fields: Vec<String>,
}

/// The page.
pub struct DeviceNew;

impl crate::pages::PageImpl for DeviceNew {}
