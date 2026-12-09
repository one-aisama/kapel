//! Kapel requirements: reading, form and wording check of a project's requirements document (R-025).

pub mod assignment;
pub mod baseline;
pub mod doc;
pub mod form;
pub mod freshness;
mod impact;
pub mod kindsfound;
pub mod outline;
pub mod own;
pub mod ready;
pub mod recovered;
pub mod redirect;
pub mod releaselog;
pub mod remark;
pub mod testmarks;
pub mod topics;
pub mod trace;
pub mod tracegate;
pub mod view;
pub mod wording;

pub use impact::Impact;
