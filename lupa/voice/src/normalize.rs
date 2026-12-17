const ONES: [&str; 20] = [
    "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
    "eleven", "twelve", "thirteen", "fourteen", "fifteen", "sixteen", "seventeen", "eighteen",
    "nineteen",
];
const TENS: [&str; 8] = [
    "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];
const SCALES: [&str; 5] = ["", "thousand", "million", "billion", "trillion"];

fn under_1000(n: u32) -> String {
    let mut parts: Vec<String> = Vec::new();
    let hundreds = n / 100;
    let rest = n % 100;
    if hundreds > 0 {
        parts.push(format!("{} hundred", ONES[hundreds as usize]));
    }
    if rest >= 20 {
        let t = TENS[(rest / 10 - 2) as usize];
        let o = rest % 10;
        if o > 0 {
            parts.push(format!("{t}-{}", ONES[o as usize]));
        } else {
            parts.push(t.to_string());
        }
    } else if rest > 0 {
        parts.push(ONES[rest as usize].to_string());
    }
    parts.join(" ")
}

fn cardinal(mut n: u64) -> String {
    if n == 0 {
        return ONES[0].to_string();
    }
    let mut parts: Vec<String> = Vec::new();
    let mut scale = 0;
    while n > 0 {
        let chunk = (n % 1000) as u32;
        if chunk != 0 {
            let mut s = under_1000(chunk);
            if !SCALES[scale].is_empty() {
                s.push(' ');
                s.push_str(SCALES[scale]);
            }
            parts.push(s);
        }
        n /= 1000;
        scale += 1;
    }
    parts.reverse();
    parts.join(" ")
}

fn digits(ds: &str) -> String {
    ds.chars()
        .filter_map(|c| c.to_digit(10))
        .map(|d| ONES[d as usize])
        .collect::<Vec<_>>()
        .join(" ")
}

fn ordinalize(words: &str) -> String {
    let (prefix, last) = match words.rfind(' ') {
        Some(i) => (&words[..=i], &words[i + 1..]),
        None => ("", words),
    };
    let (head, lw) = match last.rfind('-') {
        Some(i) => (&last[..=i], &last[i + 1..]),
        None => ("", last),
    };
    let ord = match lw {
        "one" => "first".to_string(),
        "two" => "second".to_string(),
        "three" => "third".to_string(),
        "five" => "fifth".to_string(),
        "eight" => "eighth".to_string(),
        "nine" => "ninth".to_string(),
        "twelve" => "twelfth".to_string(),
        w if w.ends_with('y') => format!("{}ieth", &w[..w.len() - 1]),
        w => format!("{w}th"),
    };
    format!("{prefix}{head}{ord}")
}

fn abbreviate(token: &str) -> Option<&'static str> {
    match token.to_ascii_lowercase().as_str() {
        "mr." => Some("Mister"),
        "mrs." => Some("Missus"),
        "ms." => Some("Miss"),
        "dr." => Some("Doctor"),
        "prof." => Some("Professor"),
        "st." => Some("Saint"),
        "vs." => Some("versus"),
        "etc." => Some("et cetera"),
        "e.g." => Some("for example"),
        "i.e." => Some("that is"),
        "approx." => Some("approximately"),
        _ => None,
    }
}

fn parse_number(chars: &[char], start: usize) -> (String, Option<String>, usize) {
    let len = chars.len();
    let mut j = start;
    let mut int = String::new();
    let mut frac: Option<String> = None;
    while j < len && chars[j].is_ascii_digit() {
        int.push(chars[j]);
        j += 1;
    }
    loop {
        if j < len && chars[j] == ',' && j + 4 <= len {
            let mut k = j + 1;
            let mut count = 0;
            while k < len && chars[k].is_ascii_digit() && count < 3 {
                count += 1;
                k += 1;
            }
            let next_is_digit = k < len && chars[k].is_ascii_digit();
            if count == 3 && !next_is_digit {
                for ch in &chars[j + 1..k] {
                    int.push(*ch);
                }
                j = k;
                continue;
            }
        }
        if frac.is_none()
            && j + 1 < len
            && chars[j] == '.'
            && chars[j + 1].is_ascii_digit()
        {
            let mut f = String::new();
            let mut k = j + 1;
            while k < len && chars[k].is_ascii_digit() {
                f.push(chars[k]);
                k += 1;
            }
            frac = Some(f);
            j = k;
            continue;
        }
        break;
    }
    let int: String = int.chars().filter(|c| *c != ',').collect();
    (int, frac, j)
}

pub fn normalize(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let len = chars.len();
    let mut out = String::with_capacity(text.len() + text.len() / 4);
    let mut i = 0;
    while i < len {
        let c = chars[i];
        let minus = c == '-' && i + 1 < len && chars[i + 1].is_ascii_digit()
            && (i == 0 || !chars[i - 1].is_ascii_alphanumeric());
        if c.is_ascii_digit() || minus {
            let start = if minus { i + 1 } else { i };
            let (int, frac, mut end) = parse_number(&chars, start);
            let glued_left = start > 0
                && (chars[start - 1].is_ascii_alphanumeric() || chars[start - 1] == '_');
            if glued_left || int.is_empty() {
                if minus {
                    out.push('-');
                }
                for ch in &chars[start..end] {
                    out.push(*ch);
                }
                i = end;
                continue;
            }
            if minus {
                out.push_str("minus ");
            }
            let leading_zero = int.len() > 1 && int.starts_with('0');
            let mut words = if int.len() > 15 || leading_zero {
                digits(&int)
            } else {
                cardinal(int.parse::<u64>().unwrap())
            };
            if let Some(f) = frac {
                words.push_str(" point ");
                words.push_str(&digits(&f));
            } else if !leading_zero && end + 2 <= len {
                let suffix: String = chars[end..end + 2].iter().collect();
                let suffix = suffix.to_ascii_lowercase();
                let boundary = end + 2 == len || !chars[end + 2].is_ascii_alphabetic();
                if boundary && matches!(suffix.as_str(), "st" | "nd" | "rd" | "th") {
                    words = ordinalize(&words);
                    end += 2;
                }
            }
            out.push_str(&words);
            if end < len && chars[end] == '%' {
                out.push_str(" percent");
                end += 1;
            }
            i = end;
        } else if c.is_ascii_alphabetic() {
            let mut j = i;
            while j < len && (chars[j].is_ascii_alphabetic() || (j > i && chars[j] == '.')) {
                j += 1;
            }
            let tok: String = chars[i..j].iter().collect();
            match abbreviate(&tok) {
                Some(rep) => out.push_str(rep),
                None => out.push_str(&tok),
            }
            i = j;
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_integers_and_decimals() {
        assert_eq!(normalize("0"), "zero");
        assert_eq!(normalize("42"), "forty-two");
        assert_eq!(normalize("100"), "one hundred");
        assert_eq!(normalize("21,000"), "twenty-one thousand");
        assert_eq!(normalize("1234567"), "one million two hundred thirty-four thousand five hundred sixty-seven");
        assert_eq!(normalize("3.14"), "three point one four");
        assert_eq!(normalize("0.5"), "zero point five");
        assert_eq!(normalize("007"), "zero zero seven");
        assert_eq!(normalize("-7"), "minus seven");
        assert_eq!(normalize("42%"), "forty-two percent");
        assert_eq!(normalize("42%."), "forty-two percent.");
    }

    #[test]
    fn expands_ordinals() {
        assert_eq!(normalize("1st"), "first");
        assert_eq!(normalize("22nd"), "twenty-second");
        assert_eq!(normalize("13th"), "thirteenth");
        assert_eq!(normalize("21st place."), "twenty-first place.");
        assert_eq!(normalize("100th"), "one hundredth");
    }

    #[test]
    fn expands_abbreviations() {
        assert_eq!(
            normalize("Dr. Smith met Mr. Jones, e.g. at 3 p.m."),
            "Doctor Smith met Mister Jones, for example at three p.m."
        );
        assert_eq!(normalize("etc. and vs. i.e. stuff."), "et cetera and versus that is stuff.");
    }

    #[test]
    fn leaves_words_and_symbols_alone() {
        assert_eq!(normalize("Hello, world."), "Hello, world.");
        assert_eq!(normalize("well-known x86"), "well-known x86");
        assert_eq!(normalize("folder_42 and 1, 23"), "folder_42 and one, twenty-three");
        assert_eq!(normalize("3.14."), "three point one four.");
    }
}
