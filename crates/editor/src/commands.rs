//! Event command names by code, and a compact, truncated rendering of
//! parameter values (the fallback for commands `cmdtext` has no wording for).

use rgx_formats::marshal::Value;

/// Short generic name of an event command code.
pub fn label(code: i64) -> String {
    let name = match code {
        0 => "(end)",
        101 => "Show Text",
        102 => "Show Choices",
        103 => "Input Number",
        104 => "Select Item",
        105 => "Show Scrolling Text",
        108 => "Comment",
        111 => "Conditional Branch",
        112 => "Loop",
        113 => "Break Loop",
        115 => "Exit Event Processing",
        117 => "Call Common Event",
        118 => "Label",
        119 => "Jump to Label",
        121 => "Control Switches",
        122 => "Control Variables",
        123 => "Control Self Switch",
        124 => "Control Timer",
        125 => "Change Gold",
        126 => "Change Items",
        127 => "Change Weapons",
        128 => "Change Armor",
        129 => "Change Party Member",
        132 => "Change Battle BGM",
        133 => "Change Battle End ME",
        134 => "Change Save Access",
        135 => "Change Menu Access",
        136 => "Change Encounter",
        137 => "Change Formation Access",
        138 => "Change Window Color",
        201 => "Transfer Player",
        202 => "Set Vehicle Location",
        203 => "Set Event Location",
        204 => "Scroll Map",
        205 => "Set Move Route",
        206 => "Get on/off Vehicle",
        211 => "Change Transparency",
        212 => "Show Animation",
        213 => "Show Balloon Icon",
        214 => "Erase Event",
        216 => "Change Player Followers",
        217 => "Gather Followers",
        221 => "Fadeout Screen",
        222 => "Fadein Screen",
        223 => "Tint Screen",
        224 => "Flash Screen",
        225 => "Shake Screen",
        230 => "Wait",
        231 => "Show Picture",
        232 => "Move Picture",
        233 => "Rotate Picture",
        234 => "Tint Picture",
        235 => "Erase Picture",
        236 => "Set Weather Effect",
        241 => "Play BGM",
        242 => "Fadeout BGM",
        243 => "Save BGM",
        244 => "Resume BGM",
        245 => "Play BGS",
        246 => "Fadeout BGS",
        249 => "Play ME",
        250 => "Play SE",
        251 => "Stop SE",
        261 => "Play Movie",
        281 => "Change Map Name Display",
        282 => "Change Tileset",
        283 => "Change Battle Back",
        284 => "Change Parallax",
        285 => "Get Location Info",
        301 => "Battle Processing",
        302 => "Shop Processing",
        303 => "Name Input Processing",
        311 => "Change HP",
        312 => "Change MP",
        313 => "Change State",
        314 => "Recover All",
        315 => "Change EXP",
        316 => "Change Level",
        317 => "Change Parameters",
        318 => "Change Skills",
        319 => "Change Equipment",
        320 => "Change Name",
        321 => "Change Class",
        322 => "Change Actor Graphic",
        323 => "Change Vehicle Graphic",
        324 => "Change Nickname",
        331 => "Change Enemy HP",
        332 => "Change Enemy MP",
        333 => "Change Enemy State",
        334 => "Enemy Recover All",
        335 => "Enemy Appear",
        336 => "Enemy Transform",
        337 => "Show Battle Animation",
        339 => "Force Action",
        340 => "Abort Battle",
        351 => "Open Menu Screen",
        352 => "Open Save Screen",
        353 => "Game Over",
        354 => "Return to Title Screen",
        355 => "Script",
        401 => "(text line)",
        402 => "When",
        403 => "When Cancel",
        404 => "(end choices)",
        405 => "(scrolling text line)",
        408 => "(comment line)",
        411 => "Else",
        412 => "(end branch)",
        413 => "Repeat Above",
        505 => "(move route step)",
        601 => "If Win",
        602 => "If Escape",
        603 => "If Lose",
        604 => "(end battle branch)",
        655 => "(script line)",
        _ => return format!("Command {code}"),
    };
    name.to_string()
}

/// Cuts text to at most `max` characters, marking the cut.
pub fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// A compact one-line rendering of a value, at most `budget` characters.
pub fn brief(v: &Value, budget: usize) -> String {
    let mut out = String::new();
    write_brief(v, &mut out, budget, 0);
    truncate(&out, budget)
}

fn write_brief(v: &Value, out: &mut String, budget: usize, depth: usize) {
    if out.chars().count() > budget {
        return;
    }
    match v {
        Value::Nil => out.push_str("nil"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Int(i) => out.push_str(&i.to_string()),
        Value::Float(f) => out.push_str(&f.to_string()),
        Value::BigInt { negative, .. } => out.push_str(if *negative { "-big" } else { "big" }),
        Value::Str(s) => {
            let text = String::from_utf8_lossy(s).replace(['\n', '\r'], " ");
            out.push('"');
            out.push_str(&truncate(&text, 40));
            out.push('"');
        }
        Value::Symbol(s) => {
            out.push(':');
            out.push_str(s);
        }
        Value::Array(items) => {
            if depth >= 2 {
                out.push_str(&format!("[{}]", items.len()));
                return;
            }
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                if out.chars().count() > budget {
                    break;
                }
                write_brief(item, out, budget, depth + 1);
            }
            out.push(']');
        }
        Value::Hash(pairs) => out.push_str(&format!("{{{} entries}}", pairs.len())),
        Value::Object { class, ivars } => {
            let short = class.rsplit("::").next().unwrap_or(class);
            // Audio files read best by name.
            if let Some(Value::Str(name)) = v.ivar("@name") {
                out.push_str(&format!("{short}({})", truncate(&String::from_utf8_lossy(name), 30)));
            } else {
                out.push_str(&format!("{short}<{}>", ivars.len()));
            }
        }
        Value::UserData { class, .. } => out.push_str(class),
        Value::Class(name) => out.push_str(name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        assert_eq!(label(101), "Show Text");
        assert_eq!(label(102), "Show Choices");
        assert_eq!(label(111), "Conditional Branch");
        assert_eq!(label(117), "Call Common Event");
        assert_eq!(label(121), "Control Switches");
        assert_eq!(label(122), "Control Variables");
        assert_eq!(label(123), "Control Self Switch");
        assert_eq!(label(201), "Transfer Player");
        assert_eq!(label(205), "Set Move Route");
        assert_eq!(label(230), "Wait");
        assert_eq!(label(250), "Play SE");
        assert_eq!(label(301), "Battle Processing");
        assert_eq!(label(355), "Script");
        assert_eq!(label(999), "Command 999");
        assert_eq!(label(-1), "Command -1");
    }

    #[test]
    fn truncation_and_brief() {
        assert_eq!(truncate("abcdef", 4), "abc…");
        assert_eq!(truncate("ab", 4), "ab");
        assert_eq!(brief(&Value::Array(vec![Value::Int(0), Value::Int(5)]), 30), "[0, 5]");
        assert!(brief(&Value::Str("x".repeat(200).into_bytes()), 30).chars().count() <= 30);
    }
}
