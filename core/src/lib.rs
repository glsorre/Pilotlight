uniffi::setup_scaffolding!();

pub mod status;
pub mod vscode;
pub mod wake;

#[uniffi::export]
pub fn greet(name: String) -> String {
    format!("Hello, {name}! (from Rust)")
}

#[cfg(test)]
mod tests {
    #[test]
    fn greets() {
        assert_eq!(super::greet("Neo".into()), "Hello, Neo! (from Rust)");
    }
}
