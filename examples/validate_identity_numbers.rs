//! Reads a JSON array of identity-number strings from stdin and prints only booleans.
//!
//! Use with locally extracted workbook values; no input values are echoed or saved.

use std::io::{self, Read};

use neocrates::{helper::core::validator::Validator, serde_json};

/// Runs the public validator API without logging sensitive input.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = String::new();
    io::stdin().read_to_string(&mut input)?;
    let values: Vec<String> =
        serde_json::from_str(&input).map_err(|_| "stdin must contain a JSON array of strings")?;
    let results: Vec<bool> = values
        .iter()
        .map(|value| Validator::is_cn_identity_number(value))
        .collect();
    serde_json::to_writer(io::stdout().lock(), &results)?;
    Ok(())
}
