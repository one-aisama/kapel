//! The data source of the pages: all area traits in one, and the offline source (R-125).

/// Builds `Source` and `Offline` from one list of the area traits.
macro_rules! areas {
    ($($module:ident :: $area:ident),* $(,)?) => {
        /// Everything the pages read and send.
        pub trait Source: $(crate::data::$module::$area +)* {}

        impl<T: $(crate::data::$module::$area +)*> Source for T {}

        $(impl crate::data::$module::$area for Offline {})*
    };
}

/// The source while no core is linked: nothing is shown as real.
pub struct Offline;

areas!(
    sessions::SessionsSource,
    work::WorkSource,
    notices::NoticeSource,
    projects::ProjectsSource,
    card::CardSource,
    newproject::NewProjectSource,
    processes::ProcessSource,
    devices::DeviceSource,
    harness::HarnessSource,
    systems::SystemsSource,
    norms::NormsSource,
    settings::SettingsSource,
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::Sample;

    #[test]
    fn offline_and_sample_are_sources() {
        let sources: [Box<dyn Source>; 2] = [Box::new(Offline), Box::new(Sample::default())];
        assert_eq!(sources.len(), 2);
    }
}
