fn is_word_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '-'
}

pub fn validate_grammar(grammar: &str) -> Result<(), String> {
    if grammar.trim().is_empty() {
        return Err("empty grammar".to_owned());
    }
    for (index, line) in grammar.lines().enumerate() {
        let line_no = index + 1;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((name, body)) = trimmed.split_once("::=") else {
            return Err(format!("line {line_no}: missing ::="));
        };
        let name = name.trim();
        if name.is_empty() || !name.chars().all(is_word_char) {
            return Err(format!("line {line_no}: invalid rule name {name:?}"));
        }
        let chars: Vec<char> = body.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            match chars[i] {
                '"' => {
                    i = skip_quoted(&chars, i, '"', line_no)?;
                }
                '[' => {
                    i = skip_quoted(&chars, i, ']', line_no)?;
                }
                ch if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' => {
                    let start = i;
                    while i < chars.len()
                        && (chars[i].is_ascii_alphanumeric() || chars[i] == '_' || chars[i] == '-')
                    {
                        i += 1;
                    }
                    let word: String = chars[start..i].iter().collect();
                    if !word.chars().all(is_word_char) {
                        return Err(format!("line {line_no}: invalid rule reference {word:?}"));
                    }
                }
                _ => i += 1,
            }
        }
    }
    Ok(())
}

fn skip_quoted(
    chars: &[char],
    start: usize,
    close: char,
    line_no: usize,
) -> Result<usize, String> {
    let mut i = start + 1;
    while i < chars.len() {
        if chars[i] == '\\' {
            i += 2;
            continue;
        }
        if chars[i] == close {
            return Ok(i + 1);
        }
        i += 1;
    }
    Err(format!("line {line_no}: unterminated {close}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_rule_names_and_references() {
        assert!(validate_grammar("root ::= tool_id\ntool_id ::= \"x\"\n").is_err());
        assert!(validate_grammar("root ::= tool-id\ntool_id ::= \"x\"\n").is_err());
        assert!(validate_grammar("root ::= \"x\"\n").is_ok());
    }

    #[test]
    fn workspace_exported_grammars_are_valid() {
        let action = crate::action_grammar();
        validate_grammar(action.as_str()).expect("action grammar");
        let grounding = crate::grounding::grammar();
        validate_grammar(grounding.as_str()).expect("grounding grammar");
    }
}
