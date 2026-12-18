import json
import os
import re
from pathlib import Path

GROUNDING_RS = Path(os.environ.get("GROUNDING_RS", Path(__file__).resolve().parents[2] / "mind" / "src" / "grounding.rs"))


def load_runtime_prompt_template():
    if not GROUNDING_RS.is_file():
        raise RuntimeError(f"runtime grounding source missing: {GROUNDING_RS}")
    text = GROUNDING_RS.read_text()
    m = re.search(r'pub const PROMPT_TEMPLATE: &str = "((?:\\.|[^"\\])*)"', text)
    if not m:
        raise RuntimeError(f"PROMPT_TEMPLATE not found in {GROUNDING_RS}")
    return json.loads('"' + m.group(1) + '"')


def load_runtime_grammar():
    if not GROUNDING_RS.is_file():
        raise RuntimeError(f"runtime grounding source missing: {GROUNDING_RS}")
    text = GROUNDING_RS.read_text()
    m = re.search(r'pub const GRAMMAR: &str =\s*r#"(.*?)"#;', text, re.S)
    if not m:
        raise RuntimeError(f"GRAMMAR not found in {GROUNDING_RS}")
    return m.group(1)


def _parse_coord(value):
    value = value.strip()
    if not value or not (value.isascii() and value.isdigit()):
        return None
    if len(value) > 1 and value.startswith("0"):
        return None
    number = int(value)
    return number if number <= 1000 else None


def _parse_field(field, key):
    rest = field.strip()
    if not rest.startswith(key):
        return None
    rest = rest[len(key):].lstrip()
    if not rest.startswith(":"):
        return None
    return _parse_coord(rest[1:])


def parse_point(text):
    if not isinstance(text, str):
        return None
    s = text.strip()
    if not (s.startswith("{") and s.endswith("}")):
        return None
    inner = s[1:-1].strip()
    if inner.count(",") != 1:
        return None
    x_field, y_field = inner.split(",", 1)
    x = _parse_field(x_field, '"x"')
    if x is None:
        return None
    y = _parse_field(y_field, '"y"')
    if y is None:
        return None
    return x, y


if __name__ == "__main__":
    good = [
        ('{"x": 0, "y": 0}', (0, 0)),
        ('{"x": 42, "y": 999}', (42, 999)),
        ('{"x": 1000, "y": 1000}', (1000, 1000)),
        ('{"x":42,"y":7}', (42, 7)),
        ('{ "x" : 42 , "y" : 7 }', (42, 7)),
    ]
    bad = [
        "", "[42,7]", "42,7", '{"x":1,"y":2,"z":3}', '{"y":2,"x":1}',
        '{"x":1001,"y":0}', '{"x":-1,"y":2}', '{"x":1.5,"y":2}',
        '{"x":01,"y":2}', '{"x":1,"y":2} extra', '{"x":"1","y":2}',
        '{"x":1}', '{"x": 1, "y": 2}<turn|>',
    ]
    for text, expected in good:
        assert parse_point(text) == expected, text
    for text in bad:
        assert parse_point(text) is None, text
    assert load_runtime_prompt_template()
    assert load_runtime_grammar().startswith("root")
    print("grounding_spec ok")
