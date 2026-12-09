//! The handle through which a running serve loop takes new project drivers and owner stops (R-010, R-060, R-134).

use crate::drive::Driver;
use crate::ownerstops::OwnerStops;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// What reaches a serve loop while it runs; every clone shares it.
#[derive(Clone, Default)]
pub struct Serving {
    added: Arc<Mutex<Vec<Driver>>>,
    stops: OwnerStops,
}

impl Serving {
    /// Has `driver` turned from the next tick of the loop on.
    pub fn add(&self, driver: Driver) {
        self.added().push(driver);
    }

    /// The owner stops the pages write to; each tick hands them to the feeds of all drivers of the loop.
    pub fn stops(&self) -> OwnerStops {
        self.stops.clone()
    }

    /// Moves the added drivers behind `drivers` and the pending stops to the feeds of all of them.
    /// Session numbers are unique over the projects, and a feed passes over those of others.
    pub(crate) fn drain(&self, drivers: &mut Vec<Driver>) {
        // Taken before the drivers: a stop for a driver added just now must not be taken without it.
        let (numbers, units) = self.stops.take();
        let installs = self.stops.take_installs();
        drivers.append(&mut self.added());
        for feed in drivers.iter().filter_map(Driver::feed_stops) {
            feed.close_sessions(&numbers);
            feed.left_queue(&units);
        }
        // Journaled by one feed; with no feed they wait here for the next tick.
        match drivers.iter().find_map(Driver::feed_stops) {
            Some(feed) => feed.hand_installs(installs),
            None => self.stops.hand_installs(installs),
        }
    }

    fn added(&self) -> MutexGuard<'_, Vec<Driver>> {
        // A list of drivers stays usable whatever a panicking holder of the lock did.
        self.added.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
