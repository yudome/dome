use crate::Grammar;

pub const PROMPT_TEMPLATE: &str = "Look at the screenshot and locate the UI element described by the target. Click the center of the target element. Output only [x,y] where x and y are integers normalized 0 to 1000 measured from the top-left of the image.\nTarget: {instruction}";
pub const GRAMMAR: &str =
    "root ::= \"[\" coord \",\" coord \"]\"\ncoord ::= \"0\" | \"1000\" | [1-9] [0-9] [0-9] | [1-9] [0-9] | [1-9]\n";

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

pub fn parse(text: &str) -> Option<GroundPoint> {
    let inner = text.trim().strip_prefix('[')?.strip_suffix(']')?;
    let mut parts = inner.split(',');
    let x = parts.next()?.trim().parse::<u16>().ok()?;
    let y = parts.next()?.trim().parse::<u16>().ok()?;
    if parts.next().is_some() || x > 1000 || y > 1000 {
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
    fn prompt_is_shared_xy_worded() {
        let prompt = prompt("Save");
        assert_eq!(
            prompt,
            "Look at the screenshot and locate the UI element described by the target. Click the center of the target element. Output only [x,y] where x and y are integers normalized 0 to 1000 measured from the top-left of the image.\nTarget: Save"
        );
        assert!(!prompt.contains("JSON"));
        assert!(GRAMMAR.contains("coord"));
    }

    #[test]
    fn parser_grammar_round_trip() {
        for point in [
            GroundPoint { x: 0, y: 0 },
            GroundPoint { x: 42, y: 999 },
            GroundPoint { x: 500, y: 500 },
            GroundPoint { x: 1000, y: 1000 },
        ] {
            let answer = format!("[{},{}]", point.x, point.y);
            assert_eq!(parse(&answer), Some(point), "{answer}");
        }
        assert_eq!(parse("[ 42 , 7 ]"), Some(GroundPoint { x: 42, y: 7 }));
        for bad in ["", "42,7", "[1,2,3]", "[1001,0]", "[-1,2]", "[1.5,2]", "[1,2] extra"] {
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
