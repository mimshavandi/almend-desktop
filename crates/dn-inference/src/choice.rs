//! Calibrated option probabilities from next-token log-probabilities (no training, no
//! labels): the "L0" method of AnyJev (Nokia Applied Research, Apache-2.0,
//! <https://github.com/nokia-applied-research/AnyJev>, <https://arxiv.org/pdf/2610.00831>),
//! written again here in Rust. No AnyJev code is used.
//!
//! A question with `n` options is asked `n` times, each time with the options in another
//! rotation and the same labels (`A`, `B`, ...). Each ask gives the log-probability of every
//! label's first token. Per ask the labels are normalised among themselves, then mapped back
//! to the options and averaged over the rotations (in log space), so a pull toward a label or
//! a position cancels. [`Prior`] removes what remains: the model's habit of favouring an
//! option whatever the question, estimated from the same averaged log-probabilities over many
//! questions, with no labels.
//!
//! This module is pure maths over the log-probabilities; the caller asks the model
//! ([`crate::llamacpp::LlamaCppBackend::answer_logprobs`]).

/// The labels the options carry, in position order.
pub const LABELS: [&str; 8] = ["A", "B", "C", "D", "E", "F", "G", "H"];

/// Rotation `r` of `n` options: position `p` holds option `(p + r) % n`.
pub fn rotation(n: usize, r: usize) -> Vec<usize> {
    (0..n).map(|p| (p + r) % n).collect()
}

fn log_softmax(x: &[f32]) -> Vec<f32> {
    let max = x.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let norm = max + x.iter().map(|v| (v - max).exp()).sum::<f32>().ln();
    x.iter().map(|v| v - norm).collect()
}

/// One option's mean log-probability over the rotations, from `asks[r]`: the label
/// log-probabilities the model gave when the options were in `rotation(n, r)`.
/// Not yet a distribution: normalise with [`probabilities`], after [`Prior::remove`].
pub fn averaged(asks: &[Vec<f32>]) -> Vec<f32> {
    let n = asks.first().map_or(0, Vec::len);
    let mut sum = vec![0.0; n];
    for (r, ask) in asks.iter().enumerate() {
        debug_assert_eq!(ask.len(), n);
        for (p, lp) in log_softmax(ask).into_iter().enumerate() {
            sum[rotation(n, r)[p]] += lp;
        }
    }
    sum.iter().map(|s| s / asks.len().max(1) as f32).collect()
}

/// A distribution over the options from log-scores.
pub fn probabilities(scores: &[f32]) -> Vec<f32> {
    log_softmax(scores).into_iter().map(f32::exp).collect()
}

/// The model's habit over a set of questions with the same options: the mean of their
/// [`averaged`] log-scores, each normalised first.
#[derive(Clone, Debug, PartialEq)]
pub struct Prior(Vec<f32>);

impl Prior {
    /// From the `averaged` scores of many questions (at least one).
    pub fn estimate(questions: &[Vec<f32>]) -> Option<Prior> {
        let n = questions.first()?.len();
        let mut sum = vec![0.0; n];
        for q in questions {
            for (s, lp) in sum.iter_mut().zip(log_softmax(q)) {
                *s += lp;
            }
        }
        let k = questions.len() as f32;
        Some(Prior(sum.into_iter().map(|s| s / k).collect()))
    }

    /// `scores` with the prior taken off.
    pub fn remove(&self, scores: &[f32]) -> Vec<f32> {
        scores.iter().zip(&self.0).map(|(s, p)| s - p).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A model that likes option 2 a little, label B a lot, and nothing else.
    fn ask(n: usize, r: usize, like_option: f32, like_label: usize) -> Vec<f32> {
        let rot = rotation(n, r);
        (0..n)
            .map(|p| {
                (if rot[p] == 2 { like_option } else { 0.0 })
                    + if p == like_label { 3.0 } else { 0.0 }
            })
            .collect()
    }

    #[test]
    fn rotations_cancel_a_pull_toward_one_label() {
        let asks: Vec<_> = (0..4).map(|r| ask(4, r, 1.0, 1)).collect();
        let p = probabilities(&averaged(&asks));
        let best = p.iter().cloned().fold(0.0, f32::max);
        assert_eq!(p[2], best);
        assert!(p[2] > 0.25);
        // Without rotating, label B wins.
        let one = probabilities(&averaged(&asks[..1]));
        assert!(one[1] > one[2]);
    }

    #[test]
    fn the_prior_takes_off_a_habit() {
        // The model always leans to option 0, whatever the question.
        let habit = |x: &[f32]| {
            x.iter()
                .enumerate()
                .map(|(i, v)| v + if i == 0 { 2.0 } else { 0.0 })
                .collect::<Vec<_>>()
        };
        let qs = [
            habit(&[0.0, 0.0, 0.0]),
            habit(&[0.0, 0.5, 0.0]),
            habit(&[0.0, 0.0, 0.5]),
        ];
        let prior = Prior::estimate(&qs).unwrap();
        let p = probabilities(&prior.remove(&qs[1]));
        assert!(p[1] > p[0] && p[1] > p[2]);
    }

    #[test]
    fn a_flat_model_stays_flat() {
        let asks: Vec<_> = (0..3).map(|_| vec![0.0; 3]).collect();
        for v in probabilities(&averaged(&asks)) {
            assert!((v - 1.0 / 3.0).abs() < 1e-6);
        }
    }
}
