//! The characters a recognition model can give, read from the configuration published with it.

/// More characters than any model has (the largest has about 19,000).
const MAX_CHARACTERS: usize = 100_000;

/// The `character_dict` list of a model's YAML configuration, in order. Only the plain subset of
/// YAML such lists use is read: one scalar per line after `- `, bare or in single quotes. `None` when there is no such list or an entry is not one of these.
pub fn parse(config: &str) -> Option<Vec<String>> {
    let mut lines = config.lines().skip_while(|l| l.trim() != "character_dict:");
    lines.next()?;
    let mut out = Vec::new();
    for line in lines {
        let Some(entry) = line.trim_start_matches(' ').strip_prefix("- ") else { break };
        out.push(scalar(entry)?);
        if out.len() > MAX_CHARACTERS {
            return None;
        }
    }
    (!out.is_empty()).then_some(out)
}

fn scalar(s: &str) -> Option<String> {
    match s.strip_prefix('\'') {
        Some(rest) => rest.strip_suffix('\'').map(|inner| inner.replace("''", "'")),
        // Double quotes bring escapes; the published lists don't use them.
        None if s.starts_with('"') => None,
        None => Some(s.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_bare_and_quoted_characters_in_order() {
        let yaml = "Global:\n  model_name: x\nPostProcess:\n  name: CTCLabelDecode\n  character_dict:\n  - '!'\n  - '\"'\n  - ''''\n  - \u{3000}\n  - é\n  - '-'\nOther: 1\n";
        assert_eq!(parse(yaml).unwrap(), ["!", "\"", "'", "\u{3000}", "é", "-"]);
    }

    #[test]
    fn a_config_without_a_readable_list_is_refused() {
        for bad in
            ["", "character_dict:", "character_dict:\nx: 1", "character_dict:\n  - \"\\n\"", "character_dict:\n  - 'a", "character_dict:\n  - '"]
        {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
    }
}
