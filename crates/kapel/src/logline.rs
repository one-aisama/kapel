//! The `eprintln` of the `kapel` program: every line for stderr is scrubbed of secret values (R-102).

/// Shadows the macro of the standard library in every module declared after this one.
macro_rules! eprintln {
    ($($arg:tt)*) => {
        ::kapel_journal::corelog::line(::core::format_args!($($arg)*))
    };
}
