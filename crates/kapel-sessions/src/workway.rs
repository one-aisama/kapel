//! Way of work chosen per model: how prepare tasks are cut and how big a unit may be (R-013).

use std::collections::HashMap;

/// How prepare tasks are cut; closed list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrepareTasks {
    PerUnit,
    PerModuleBatch,
}

/// The way of work of one model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WayOfWork {
    pub prepare_tasks: PrepareTasks,
    pub max_unit_lines: u32,
}

/// Errors of the way table.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum WayError {
    #[error("max_unit_lines must be above zero")]
    ZeroLines,
}

/// Ways of work by model name, with a default for unknown models.
#[derive(Debug, Clone)]
pub struct WayTable {
    default: WayOfWork,
    ways: HashMap<String, WayOfWork>,
}

impl WayTable {
    /// Table that answers `default` for every model until one is set.
    pub fn new(default: WayOfWork) -> Result<Self, WayError> {
        check(&default)?;
        Ok(Self {
            default,
            ways: HashMap::new(),
        })
    }

    /// Set the way of a model; a way with zero lines is refused.
    pub fn set(&mut self, model: &str, way: WayOfWork) -> Result<(), WayError> {
        check(&way)?;
        self.ways.insert(model.to_owned(), way);
        Ok(())
    }

    /// Way of a model; the default for an unknown one.
    pub fn way_for(&self, model: &str) -> WayOfWork {
        self.ways.get(model).copied().unwrap_or(self.default)
    }
}

fn check(way: &WayOfWork) -> Result<(), WayError> {
    if way.max_unit_lines == 0 {
        return Err(WayError::ZeroLines);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEFAULT: WayOfWork = WayOfWork {
        prepare_tasks: PrepareTasks::PerUnit,
        max_unit_lines: 150,
    };
    const BATCH: WayOfWork = WayOfWork {
        prepare_tasks: PrepareTasks::PerModuleBatch,
        max_unit_lines: 40,
    };

    #[test]
    fn set_way_is_returned() -> Result<(), WayError> {
        let mut table = WayTable::new(DEFAULT)?;
        table.set("small", BATCH)?;
        assert_eq!(table.way_for("small"), BATCH);
        Ok(())
    }

    #[test]
    fn unknown_model_gets_default() -> Result<(), WayError> {
        let mut table = WayTable::new(DEFAULT)?;
        table.set("small", BATCH)?;
        assert_eq!(table.way_for("other"), DEFAULT);
        Ok(())
    }

    #[test]
    fn zero_lines_is_refused() -> Result<(), WayError> {
        let mut table = WayTable::new(DEFAULT)?;
        let zero = WayOfWork {
            max_unit_lines: 0,
            ..BATCH
        };
        assert_eq!(table.set("small", zero), Err(WayError::ZeroLines));
        assert_eq!(table.way_for("small"), DEFAULT);
        Ok(())
    }
}
