#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Operation {
    ToggleMute,
    Adjust(i8),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Control<'a> {
    pub input: bool,
    pub uid: &'a str,
    pub name: &'a str,
    pub operation: Operation,
}

impl<'a> Control<'a> {
    pub fn parse(args: &'a [String]) -> Option<Self> {
        let [scope, uid, name, command, rest @ ..] = args else {
            return None;
        };
        let input = match scope.as_str() {
            "input" => true,
            "output" => false,
            _ => return None,
        };
        if uid.is_empty() || name.is_empty() {
            return None;
        }
        let operation = match (command.as_str(), rest) {
            ("mute", []) => Operation::ToggleMute,
            ("adjust", [value]) => {
                let step = value.parse::<i8>().ok()?;
                if !(-25..=25).contains(&step) || step == 0 {
                    return None;
                }
                Operation::Adjust(step)
            }
            _ => return None,
        };
        Some(Self {
            input,
            uid,
            name,
            operation,
        })
    }
}
