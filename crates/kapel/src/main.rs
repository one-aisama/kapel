//! Entry point of the `kapel` program: for now it only prints the version; commands come per the plan.

fn main() {
    println!("kapel {}", version());
}

/// Version of the program, from the package manifest.
fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    #[test]
    fn version_is_the_package_version() {
        assert_eq!(super::version(), "0.1.0");
    }
}
