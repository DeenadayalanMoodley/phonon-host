//! Settings an engine program offers (protocol 1's `OPTIONS` and `SET` requests, see
//! `catalog/ENGINE-HOSTS.md`): the program says what can be set, ScanMaster shows it and sends the user's
//! choices. An engine program that offers none simply refuses `OPTIONS`.

/// How an option is chosen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OptionKind {
    /// On or off; the value is `1` or `0`.
    Check,
    /// One of the `(value, label)` choices.
    Choice(Vec<(String, String)>),
    /// Not a setting: something the program can do. `native-pitch` means it makes the pitch itself, so ScanMaster
    /// sends the speech pitch with `SPEAK` and does not shift the audio again.
    Capability,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineOption {
    pub id: String,
    pub label: String,
    pub kind: OptionKind,
    pub default: String,
}

/// The capability id of a program that applies the pitch itself.
pub const NATIVE_PITCH: &str = "native-pitch";

fn clean(s: &str) -> String {
    s.replace(['\t', '\n', '\r'], " ").replace(['|'], "/")
}

impl EngineOption {
    pub fn check(id: &str, label: &str, default: bool) -> Self {
        Self { id: id.into(), label: label.into(), kind: OptionKind::Check, default: if default { "1" } else { "0" }.into() }
    }

    pub fn choice(id: &str, label: &str, choices: &[(&str, &str)], default: &str) -> Self {
        Self { id: id.into(), label: label.into(), kind: OptionKind::Choice(choices.iter().map(|(v, l)| (v.to_string(), l.to_string())).collect()), default: default.into() }
    }

    pub fn capability(id: &str) -> Self {
        Self { id: id.into(), label: String::new(), kind: OptionKind::Capability, default: String::new() }
    }

    /// Whether `value` can be chosen for this option.
    pub fn allows(&self, value: &str) -> bool {
        match &self.kind {
            OptionKind::Check => value == "0" || value == "1",
            OptionKind::Choice(list) => list.iter().any(|(v, _)| v == value),
            OptionKind::Capability => false,
        }
    }

    /// The payload of an `OPTION` frame: `id TAB label TAB kind TAB default TAB value=label|value=label`.
    pub fn to_line(&self) -> String {
        let (kind, choices) = match &self.kind {
            OptionKind::Check => ("check", String::new()),
            OptionKind::Choice(list) => ("choice", list.iter().map(|(v, l)| format!("{}={}", clean(v), clean(l))).collect::<Vec<_>>().join("|")),
            OptionKind::Capability => ("capability", String::new()),
        };
        format!("{}\t{}\t{kind}\t{}\t{choices}", clean(&self.id), clean(&self.label), clean(&self.default))
    }

    pub fn from_line(line: &str) -> Option<Self> {
        let mut f = line.split('\t');
        let id = f.next().filter(|s| !s.is_empty())?.to_string();
        let label = f.next()?.to_string();
        let kind = f.next()?;
        let default = f.next().unwrap_or("").to_string();
        let choices = f.next().unwrap_or("");
        let kind = match kind {
            "check" => OptionKind::Check,
            "capability" => OptionKind::Capability,
            "choice" => {
                let list: Vec<(String, String)> = choices.split('|').filter_map(|c| c.split_once('=')).map(|(v, l)| (v.to_string(), l.to_string())).collect();
                if list.is_empty() {
                    return None;
                }
                OptionKind::Choice(list)
            }
            _ => return None,
        };
        Some(Self { id, label, kind, default })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_survive_the_pipe() {
        for option in [
            EngineOption::check("gpu", "Use the &graphics card", true),
            EngineOption::choice("pause", "Pause length", &[("shorter", "Shorter"), ("default", "Default")], "default"),
            EngineOption::capability(NATIVE_PITCH),
            EngineOption::choice("adapter", "Graphics adapter", &[("", "Automatic"), ("ab12", "A card")], ""),
        ] {
            assert_eq!(EngineOption::from_line(&option.to_line()), Some(option));
        }
        assert_eq!(EngineOption::from_line("x\ty\tmystery\t"), None);
        assert_eq!(EngineOption::from_line(""), None);
    }

    #[test]
    fn only_offered_values_are_allowed() {
        let pause = EngineOption::choice("pause", "p", &[("shorter", "S")], "shorter");
        assert!(pause.allows("shorter") && !pause.allows("longer"));
        let gpu = EngineOption::check("gpu", "g", true);
        assert!(gpu.allows("0") && !gpu.allows("yes"));
        assert!(!EngineOption::capability("c").allows(""));
    }
}
