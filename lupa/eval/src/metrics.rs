use lupa_mind::Action;

pub fn normalize_words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

pub fn normalize_chars(text: &str) -> Vec<char> {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

pub fn levenshtein<T: Eq>(reference: &[T], hypothesis: &[T]) -> usize {
    if reference.is_empty() {
        return hypothesis.len();
    }
    if hypothesis.is_empty() {
        return reference.len();
    }
    let mut prev: Vec<usize> = (0..=hypothesis.len()).collect();
    let mut cur = vec![0usize; hypothesis.len() + 1];
    for (i, a) in reference.iter().enumerate() {
        cur[0] = i + 1;
        for (j, b) in hypothesis.iter().enumerate() {
            let cost = usize::from(a != b);
            cur[j + 1] = (prev[j + 1] + 1).min(cur[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[hypothesis.len()]
}

pub fn wer(reference: &str, hypothesis: &str) -> f64 {
    let reference = normalize_words(reference);
    let hypothesis = normalize_words(hypothesis);
    if reference.is_empty() {
        return if hypothesis.is_empty() { 0.0 } else { 1.0 };
    }
    levenshtein(&reference, &hypothesis) as f64 / reference.len() as f64
}

pub fn corpus_wer(pairs: &[(&str, &str)]) -> f64 {
    let mut errors = 0usize;
    let mut words = 0usize;
    for (reference, hypothesis) in pairs {
        let reference = normalize_words(reference);
        let hypothesis = normalize_words(hypothesis);
        words += reference.len();
        errors += levenshtein(&reference, &hypothesis);
    }
    if words == 0 {
        return 0.0;
    }
    errors as f64 / words as f64
}

pub fn cer(reference: &str, hypothesis: &str) -> f64 {
    let reference = normalize_chars(reference);
    let hypothesis = normalize_chars(hypothesis);
    if reference.is_empty() {
        return if hypothesis.is_empty() { 0.0 } else { 1.0 };
    }
    levenshtein(&reference, &hypothesis) as f64 / reference.len() as f64
}

pub fn corpus_cer(pairs: &[(&str, &str)]) -> f64 {
    let mut errors = 0usize;
    let mut chars = 0usize;
    for (reference, hypothesis) in pairs {
        let reference = normalize_chars(reference);
        let hypothesis = normalize_chars(hypothesis);
        chars += reference.len();
        errors += levenshtein(&reference, &hypothesis);
    }
    if chars == 0 {
        return 0.0;
    }
    errors as f64 / chars as f64
}

pub fn precision(tp: u64, fp: u64) -> f64 {
    if tp + fp == 0 {
        0.0
    } else {
        tp as f64 / (tp + fp) as f64
    }
}

pub fn recall(tp: u64, false_negatives: u64) -> f64 {
    if tp + false_negatives == 0 {
        0.0
    } else {
        tp as f64 / (tp + false_negatives) as f64
    }
}

pub fn f1(tp: u64, fp: u64, false_negatives: u64) -> f64 {
    let p = precision(tp, fp);
    let r = recall(tp, false_negatives);
    if p + r == 0.0 {
        0.0
    } else {
        2.0 * p * r / (p + r)
    }
}

pub fn false_accepts_per_hour(false_accepts: u64, hours: f64) -> f64 {
    if hours <= 0.0 {
        return f64::INFINITY;
    }
    false_accepts as f64 / hours
}

pub fn topk_accuracy(expected: &[usize], ranked: &[Vec<usize>], k: usize) -> f64 {
    if expected.is_empty() {
        return 0.0;
    }
    let hits = expected
        .iter()
        .zip(ranked)
        .filter(|(label, predictions)| predictions.iter().take(k).any(|p| p == *label))
        .count();
    hits as f64 / expected.len() as f64
}

pub fn top1_accuracy(expected: &[usize], predicted: &[usize]) -> f64 {
    if expected.is_empty() {
        return 0.0;
    }
    let hits = expected
        .iter()
        .zip(predicted)
        .filter(|(label, prediction)| label == prediction)
        .count();
    hits as f64 / expected.len() as f64
}

pub fn top5_accuracy(expected: &[usize], ranked: &[Vec<usize>]) -> f64 {
    topk_accuracy(expected, ranked, 5)
}

pub fn exact_match(expected: &str, actual: &str) -> bool {
    expected.trim() == actual.trim()
}

pub fn action_matches(expected: &str, actual: &str) -> bool {
    match (Action::parse(expected), Action::parse(actual)) {
        (Ok(expected), Ok(actual)) => expected == actual,
        _ => false,
    }
}

pub fn action_accuracy(expected: &[&str], actual: &[&str]) -> f64 {
    if expected.is_empty() {
        return 0.0;
    }
    let hits = expected
        .iter()
        .zip(actual)
        .filter(|(expected, actual)| action_matches(expected, actual))
        .count();
    hits as f64 / expected.len() as f64
}

pub fn poisson_upper95(hits: u64, hours: f64) -> f64 {
    if hours <= 0.0 {
        return f64::INFINITY;
    }
    let target = 0.05f64;
    let cdf = |mu: f64| -> f64 {
        let mut term = (-mu).exp();
        if hits == 0 {
            return term;
        }
        let mut sum = term;
        for k in 1..=hits {
            term *= mu / k as f64;
            sum += term;
        }
        sum
    };
    let mut lo = 0.0f64;
    let mut hi = (hits as f64 + 1.0) * 4.0;
    while cdf(hi) > target {
        hi *= 2.0;
    }
    for _ in 0..100 {
        let mid = (lo + hi) / 2.0;
        if cdf(mid) > target {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    ((lo + hi) / 2.0) / hours
}

pub fn pass_rate(passed: u64, total: u64) -> f64 {
    if total == 0 {
        0.0
    } else {
        passed as f64 / total as f64
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BBox {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl BBox {
    pub const fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }

    pub fn area(&self) -> f64 {
        if self.w <= 0.0 || self.h <= 0.0 {
            0.0
        } else {
            self.w * self.h
        }
    }

    pub fn iou(&self, other: &Self) -> f64 {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = (self.x + self.w).min(other.x + other.w);
        let y1 = (self.y + self.h).min(other.y + other.h);
        let width = x1 - x0;
        let height = y1 - y0;
        let inter = if width <= 0.0 || height <= 0.0 {
            0.0
        } else {
            width * height
        };
        let union = self.area() + other.area() - inter;
        if union <= 0.0 {
            0.0
        } else {
            inter / union
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Detection {
    pub image_id: u64,
    pub bbox: BBox,
    pub class_id: usize,
    pub score: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundTruth {
    pub image_id: u64,
    pub bbox: BBox,
    pub class_id: usize,
}

pub fn average_precision(
    detections: &[Detection],
    ground_truths: &[GroundTruth],
    class_id: usize,
    iou_threshold: f64,
) -> f64 {
    let gts: Vec<&GroundTruth> = ground_truths
        .iter()
        .filter(|gt| gt.class_id == class_id)
        .collect();
    if gts.is_empty() {
        return 0.0;
    }
    let mut dets: Vec<&Detection> = detections
        .iter()
        .filter(|det| det.class_id == class_id)
        .collect();
    dets.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut used = vec![false; gts.len()];
    let mut tp = Vec::with_capacity(dets.len());
    let mut fp = Vec::with_capacity(dets.len());
    let mut cumulative_tp = 0usize;
    let mut cumulative_fp = 0usize;
    for det in dets {
        let mut best: Option<(usize, f64)> = None;
        for (index, gt) in gts.iter().enumerate() {
            if used[index] || det.image_id != gt.image_id {
                continue;
            }
            let iou = det.bbox.iou(&gt.bbox);
            if iou >= iou_threshold && best.is_none_or(|(_, best_iou)| iou > best_iou) {
                best = Some((index, iou));
            }
        }
        let matched = match best {
            Some((index, _)) => {
                used[index] = true;
                true
            }
            None => false,
        };
        if matched {
            cumulative_tp += 1;
        } else {
            cumulative_fp += 1;
        }
        tp.push(cumulative_tp);
        fp.push(cumulative_fp);
    }
    if tp.is_empty() {
        return 0.0;
    }
    let recalls: Vec<f64> = tp
        .iter()
        .zip(&fp)
        .map(|(&t, _)| t as f64 / gts.len() as f64)
        .collect();
    let precisions: Vec<f64> = tp
        .iter()
        .zip(&fp)
        .map(|(&t, &f)| t as f64 / (t + f) as f64)
        .collect();
    let mut envelope = precisions.clone();
    for index in (0..envelope.len().saturating_sub(1)).rev() {
        envelope[index] = envelope[index].max(envelope[index + 1]);
    }
    let mut total = 0.0;
    for step in 0..=100 {
        let threshold = step as f64 / 100.0;
        let mut best = 0.0f64;
        for (index, &r) in recalls.iter().enumerate() {
            if r >= threshold {
                best = best.max(envelope[index]);
            }
        }
        total += best;
    }
    total / 101.0
}

pub fn map_at(detections: &[Detection], ground_truths: &[GroundTruth], iou_threshold: f64) -> f64 {
    let mut classes: Vec<usize> = ground_truths.iter().map(|gt| gt.class_id).collect();
    classes.sort_unstable();
    classes.dedup();
    if classes.is_empty() {
        return 0.0;
    }
    let sum: f64 = classes
        .iter()
        .map(|&class| average_precision(detections, ground_truths, class, iou_threshold))
        .sum();
    sum / classes.len() as f64
}

pub fn map_coco(detections: &[Detection], ground_truths: &[GroundTruth]) -> f64 {
    let mut total = 0.0;
    for step in 0..10 {
        let threshold = 0.5 + step as f64 * 0.05;
        total += map_at(detections, ground_truths, threshold);
    }
    total / 10.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wer_known_values() {
        assert_eq!(wer("the quick brown fox", "the quick brown fox."), 0.0);
        assert_eq!(wer("The QUICK, brown fox", "the quick brown fox"), 0.0);
        assert!((wer("a b c d", "a x c") - 0.5).abs() < 1e-9);
        assert!((wer("a b c", "a b c d e") - 2.0 / 3.0).abs() < 1e-9);
        assert_eq!(wer("", ""), 0.0);
        assert_eq!(wer("a", ""), 1.0);
        assert_eq!(wer("", "a"), 1.0);
    }

    #[test]
    fn corpus_wer_aggregates_words() {
        let pairs = [("a b", "a x"), ("c d e", "c d e"), ("f g h i", "f g h i")];
        assert!((corpus_wer(&pairs) - 1.0 / 9.0).abs() < 1e-9);
        assert_eq!(corpus_wer(&[]), 0.0);
    }

    #[test]
    fn cer_known_values() {
        assert_eq!(cer("hello world", "HELLO WORLD!"), 0.0);
        assert!((cer("hello", "helo") - 0.2).abs() < 1e-9);
        assert!((cer("abc", "axc") - 1.0 / 3.0).abs() < 1e-9);
        assert_eq!(cer("ab", "ABCD"), 1.0);
        assert_eq!(cer("", ""), 0.0);
        let pairs = [("hello", "helo"), ("abc", "axc")];
        assert!((corpus_cer(&pairs) - 2.0 / 8.0).abs() < 1e-9);
        assert_eq!(corpus_cer(&[]), 0.0);
    }

    #[test]
    fn detection_metrics_known_values() {
        assert_eq!(precision(3, 1), 0.75);
        assert_eq!(precision(0, 0), 0.0);
        assert_eq!(recall(3, 1), 0.75);
        assert_eq!(recall(0, 0), 0.0);
        assert_eq!(f1(0, 0, 0), 0.0);
        assert!((f1(3, 1, 1) - 0.75).abs() < 1e-9);
        assert_eq!(false_accepts_per_hour(1, 2.0), 0.5);
        assert!(false_accepts_per_hour(1, 0.0).is_infinite());
    }

    #[test]
    fn poisson_upper95_known_values() {
        assert!((poisson_upper95(0, 1.0) - 2.9957322735539895).abs() < 1e-6);
        assert!((poisson_upper95(1, 1.0) - 4.743864518390577).abs() < 1e-5);
        assert!((poisson_upper95(2, 1.0) - 6.295793621871988).abs() < 1e-5);
        assert!((poisson_upper95(5, 1.0) - 10.513034908741535).abs() < 1e-4);
        assert!((poisson_upper95(0, 11.0) - 2.9957322735539895 / 11.0).abs() < 1e-6);
        assert!(poisson_upper95(0, 0.0).is_infinite());
    }

    #[test]
    fn topk_accuracy_known_values() {
        let expected = [0, 1, 2, 3];
        let predicted = [0, 2, 2, 9];
        assert_eq!(top1_accuracy(&expected, &predicted), 0.5);
        let ranked = vec![
            vec![5, 0],
            vec![1],
            vec![9, 8, 7, 6, 2],
            vec![3, 0, 1, 2, 4],
        ];
        assert_eq!(top5_accuracy(&expected, &ranked), 1.0);
        assert_eq!(topk_accuracy(&expected, &ranked, 2), 0.75);
        assert_eq!(top1_accuracy(&[], &[]), 0.0);
    }

    #[test]
    fn exact_match_and_action_accuracy() {
        assert!(exact_match("click #1", " click #1 "));
        assert!(!exact_match("click #1", "click #2"));
        assert!(action_matches("click #1", "click #1"));
        assert!(!action_matches("click #1", "click #2"));
        assert!(!action_matches("bogus", "click #1"));
        let accuracy = action_accuracy(
            &["click #1", "key ctrl+s", "bogus"],
            &["click #1", "key ctrl+s", "click #1"],
        );
        assert!((accuracy - 2.0 / 3.0).abs() < 1e-9);
        assert_eq!(pass_rate(19, 20), 0.95);
        assert_eq!(pass_rate(0, 0), 0.0);
    }

    #[test]
    fn bbox_iou_known_values() {
        let a = BBox::new(0.0, 0.0, 10.0, 10.0);
        let b = BBox::new(0.0, 0.0, 10.0, 10.0);
        assert_eq!(a.iou(&b), 1.0);
        let c = BBox::new(5.0, 0.0, 10.0, 10.0);
        assert!((c.iou(&a) - 50.0 / 150.0).abs() < 1e-9);
        let d = BBox::new(20.0, 20.0, 5.0, 5.0);
        assert_eq!(a.iou(&d), 0.0);
    }

    #[test]
    fn average_precision_false_positive_before_true_positive() {
        let gt = [GroundTruth {
            image_id: 1,
            bbox: BBox::new(0.0, 0.0, 10.0, 10.0),
            class_id: 1,
        }];
        let dets = [
            Detection {
                image_id: 1,
                bbox: BBox::new(50.0, 50.0, 10.0, 10.0),
                class_id: 1,
                score: 0.9,
            },
            Detection {
                image_id: 1,
                bbox: BBox::new(0.0, 0.0, 10.0, 10.0),
                class_id: 1,
                score: 0.8,
            },
        ];
        let ap = average_precision(&dets, &gt, 1, 0.5);
        assert!((ap - 0.5).abs() < 1e-9, "{ap}");
    }

    #[test]
    fn average_precision_missed_ground_truth() {
        let gts = [
            GroundTruth {
                image_id: 1,
                bbox: BBox::new(0.0, 0.0, 10.0, 10.0),
                class_id: 1,
            },
            GroundTruth {
                image_id: 1,
                bbox: BBox::new(100.0, 100.0, 10.0, 10.0),
                class_id: 1,
            },
        ];
        let dets = [Detection {
            image_id: 1,
            bbox: BBox::new(0.0, 0.0, 10.0, 10.0),
            class_id: 1,
            score: 0.9,
        }];
        let ap = average_precision(&dets, &gts, 1, 0.5);
        assert!((ap - 51.0 / 101.0).abs() < 1e-9, "{ap}");
    }

    #[test]
    fn average_precision_does_not_match_across_images() {
        let gts = [
            GroundTruth {
                image_id: 1,
                bbox: BBox::new(0.0, 0.0, 10.0, 10.0),
                class_id: 1,
            },
            GroundTruth {
                image_id: 2,
                bbox: BBox::new(100.0, 100.0, 10.0, 10.0),
                class_id: 1,
            },
        ];
        let crossed = [
            Detection {
                image_id: 1,
                bbox: BBox::new(100.0, 100.0, 10.0, 10.0),
                class_id: 1,
                score: 0.9,
            },
            Detection {
                image_id: 2,
                bbox: BBox::new(0.0, 0.0, 10.0, 10.0),
                class_id: 1,
                score: 0.8,
            },
        ];
        assert_eq!(average_precision(&crossed, &gts, 1, 0.5), 0.0);
        let matched = [
            Detection {
                image_id: 1,
                bbox: BBox::new(0.0, 0.0, 10.0, 10.0),
                class_id: 1,
                score: 0.8,
            },
            Detection {
                image_id: 2,
                bbox: BBox::new(100.0, 100.0, 10.0, 10.0),
                class_id: 1,
                score: 0.9,
            },
        ];
        assert_eq!(average_precision(&matched, &gts, 1, 0.5), 1.0);
    }

    #[test]
    fn map_coco_averages_iou_thresholds() {
        let gt = [GroundTruth {
            image_id: 1,
            bbox: BBox::new(0.0, 0.0, 10.0, 10.0),
            class_id: 1,
        }];
        let perfect = [Detection {
            image_id: 1,
            bbox: BBox::new(0.0, 0.0, 10.0, 10.0),
            class_id: 1,
            score: 0.9,
        }];
        assert_eq!(map_at(&perfect, &gt, 0.5), 1.0);
        assert_eq!(map_coco(&perfect, &gt), 1.0);
        let shifted = [Detection {
            image_id: 1,
            bbox: BBox::new(2.0, 0.0, 10.0, 10.0),
            class_id: 1,
            score: 0.9,
        }];
        assert_eq!(map_at(&shifted, &gt, 0.5), 1.0);
        assert_eq!(map_at(&shifted, &gt, 0.75), 0.0);
        assert_eq!(map_coco(&shifted, &gt), 0.4);
    }
}
