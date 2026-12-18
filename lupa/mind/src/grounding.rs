use crate::Grammar;

pub const PROMPT_TEMPLATE: &str = "Look at the screenshot and locate the UI element described by the target. Click the center of the target element. Output only a JSON object {\"x\": <int>, \"y\": <int>} where x and y are normalized coordinates between 0 and 1000 measured from the top-left of the image.\nTarget: {instruction}";
pub const GRAMMAR: &str = r#"root ::= "{" ws "\"x\"" ws ":" ws coord ws "," ws "\"y\"" ws ":" ws coord ws "}"
ws ::= " "?
coord ::= "0" | "1000" | [1-9] [0-9] [0-9] | [1-9] [0-9] | [1-9]
"#;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GroundPoint {
    pub x: u16,
    pub y: u16,
}

pub fn prompt(instruction: &str) -> String {
    PROMPT_TEMPLATE.replace("{instruction}", instruction)
}

pub fn grammar() -> Grammar {
    Grammar(GRAMMAR.to_owned())
}

fn parse_coord(value: &str) -> Option<u16> {
    let value = value.trim();
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    if value.len() > 1 && value.starts_with('0') {
        return None;
    }
    let value = value.parse::<u16>().ok()?;
    (value <= 1000).then_some(value)
}

fn parse_field(field: &str, key: &str) -> Option<u16> {
    let rest = field.trim().strip_prefix(key)?.trim_start();
    let value = rest.strip_prefix(':')?;
    parse_coord(value)
}

pub fn parse(text: &str) -> Option<GroundPoint> {
    let inner = text.trim().strip_prefix('{')?.strip_suffix('}')?.trim();
    let (x_field, y_field) = inner.split_once(',')?;
    let x = parse_field(x_field, "\"x\"")?;
    let y = parse_field(y_field, "\"y\"")?;
    if x > 1000 || y > 1000 {
        return None;
    }
    Some(GroundPoint { x, y })
}

pub fn point_to_window(
    point: GroundPoint,
    image_width: u32,
    image_height: u32,
    scale: f32,
) -> Option<(f32, f32)> {
    if image_width == 0 || image_height == 0 || !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    let x = f32::from(point.x) / 1000.0 * image_width as f32 / scale;
    let y = f32::from(point.y) / 1000.0 * image_height as f32 / scale;
    Some((x, y))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_is_shared_matches_trainer_json_wording() {
        let prompt = prompt("Save");
        assert_eq!(
            prompt,
            "Look at the screenshot and locate the UI element described by the target. Click the center of the target element. Output only a JSON object {\"x\": <int>, \"y\": <int>} where x and y are normalized coordinates between 0 and 1000 measured from the top-left of the image.\nTarget: Save"
        );
        assert!(prompt.contains("JSON object"));
        assert!(!prompt.contains("[x,y]"));
        assert!(GRAMMAR.contains("coord"));
        assert!(GRAMMAR.contains("\"\\\"x\\\"\""));
        assert!(GRAMMAR.contains("ws ::= \" \"?"));
    }

    #[test]
    fn parser_grammar_round_trip() {
        for point in [
            GroundPoint { x: 0, y: 0 },
            GroundPoint { x: 42, y: 999 },
            GroundPoint { x: 500, y: 500 },
            GroundPoint { x: 1000, y: 1000 },
        ] {
            let answer = format!("{{\"x\": {}, \"y\": {}}}", point.x, point.y);
            assert_eq!(parse(&answer), Some(point), "{answer}");
            let compact = format!("{{\"x\":{},\"y\":{}}}", point.x, point.y);
            assert_eq!(parse(&compact), Some(point), "{compact}");
        }
        assert_eq!(
            parse("{ \"x\" : 42 , \"y\" : 7 }"),
            Some(GroundPoint { x: 42, y: 7 })
        );
        for bad in [
            "",
            "[42,7]",
            "42,7",
            "{\"x\":1,\"y\":2,\"z\":3}",
            "{\"y\":2,\"x\":1}",
            "{\"x\":1001,\"y\":0}",
            "{\"x\":-1,\"y\":2}",
            "{\"x\":1.5,\"y\":2}",
            "{\"x\":01,\"y\":2}",
            "{\"x\":1,\"y\":2} extra",
            "{\"x\":\"1\",\"y\":2}",
            "{\"x\":1}",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn point_maps_to_window_with_hidpi_scale() {
        let point = GroundPoint { x: 500, y: 500 };
        assert_eq!(
            point_to_window(point, 800, 600, 2.0),
            Some((200.0, 150.0))
        );
        assert_eq!(
            point_to_window(point, 800, 600, 1.0),
            Some((400.0, 300.0))
        );
        assert_eq!(
            point_to_window(GroundPoint { x: 1000, y: 1000 }, 1600, 900, 2.0),
            Some((800.0, 450.0))
        );
        assert_eq!(point_to_window(point, 800, 600, 0.0), None);
    }
}
