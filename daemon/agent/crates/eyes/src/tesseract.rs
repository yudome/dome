use crate::{Ocr, Text};
use dome_core::{Rect, Result};
use image::RgbImage;
use std::{io::Write, process::{Command, Stdio}};

pub struct Tesseract { pub lang: String }

impl Tesseract {
    pub fn find(lang: &str) -> Option<Self> {
        let out = Command::new("tesseract").arg("--list-langs").stderr(Stdio::null()).output().ok()?;
        let have = String::from_utf8_lossy(&out.stdout).to_string();
        let lang: Vec<&str> = lang.split('+').filter(|l| have.lines().any(|h| h == *l)).collect();
        (!lang.is_empty()).then(|| Tesseract { lang: lang.join("+") })
    }
}

impl Ocr for Tesseract {
    fn read(&self, img: &RgbImage) -> Result<Vec<Text>> {
        let mut c = Command::new("tesseract").args(["stdin", "stdout", "-l", &self.lang, "--psm", "11", "tsv"]).env("OMP_THREAD_LIMIT", "2")
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
        let mut pipe = c.stdin.take().unwrap();
        let zoom = if img.width() * img.height() < 1_600_000 { 2 } else { 1 };
        let big = image::imageops::resize(img, img.width() * zoom, img.height() * zoom, image::imageops::FilterType::Triangle);
        let out = std::thread::scope(|s| {
            s.spawn(move || { let _ = write!(pipe, "P6\n{} {}\n255\n", big.width(), big.height()).and_then(|_| pipe.write_all(big.as_raw())); });
            c.wait_with_output()
        })?;
        anyhow::ensure!(out.status.success(), "tesseract failed");
        Ok(lines(&String::from_utf8_lossy(&out.stdout), zoom as i32))
    }
}

pub fn lines(tsv: &str, scale: i32) -> Vec<Text> {
    let mut out: Vec<(Vec<String>, Text)> = vec![];
    for l in tsv.lines().skip(1) {
        let f: Vec<&str> = l.splitn(12, '\t').collect();
        if f.len() < 12 || f[0] != "5" || f[11].trim().is_empty() { continue }
        let n = |i: usize| f[i].parse::<f32>().unwrap_or(0.0);
        let sure = n(10) / 100.0;
        if sure < 0.2 { continue }
        let at = Rect { x: n(6) as i32 / scale, y: n(7) as i32 / scale, w: n(8) as i32 / scale, h: n(9) as i32 / scale };
        let row: Vec<String> = f[1..5].iter().map(|s| s.to_string()).collect();
        match out.last_mut().filter(|(r, t)| *r == row && at.x - (t.at.x + t.at.w) < t.at.h.max(at.h) * 3 / 2) {
            Some((_, t)) => { t.text += " "; t.text += f[11]; t.sure = t.sure.min(sure); t.at = crate::join(t.at, at); }
            None => out.push((row, Text { at, text: f[11].into(), sure })),
        }
    }
    out.into_iter().map(|t| t.1).filter(|t| t.sure >= 0.5 || t.text.chars().count() > 2).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn words_join_into_lines_and_far_ones_stay_apart() {
        let tsv = "level\tpage\n1\t1\t0\t0\t0\t0\t0\t0\t900\t90\t-1\t\n5\t1\t1\t1\t1\t1\t20\t10\t60\t20\t96\tSave\n5\t1\t1\t1\t1\t2\t90\t10\t40\t20\t80\tas\n5\t1\t1\t1\t1\t3\t400\t10\t60\t20\t91\tQuit\n5\t1\t2\t1\t1\t1\t0\t90\t9\t9\t5\t~\n";
        assert_eq!(lines(tsv, 2), [Text { at: Rect { x: 10, y: 5, w: 55, h: 10 }, text: "Save as".into(), sure: 0.8 },
            Text { at: Rect { x: 200, y: 5, w: 30, h: 10 }, text: "Quit".into(), sure: 0.91 }]);
    }
}
