//! Pure Robinson-Fisher Naive Bayes scoring (`SpamBayes` / `bogofilter` style).

const PROB_EPS: f64 = 1e-9;

/// Corpus-wide trained message counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CorpusCounts {
    pub nspam: u32,
    pub nham: u32,
}

/// Per-token spam and ham document counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TokenCounts {
    pub spam: u32,
    pub ham: u32,
}

/// Robinson-Fisher tuning parameters.
#[derive(Debug, Clone, Copy)]
pub struct BayesParams {
    /// Prior spam probability for an unseen token (Robinson `x`).
    pub prior: f64,
    /// Strength of the prior (Robinson `s`).
    pub strength: f64,
    /// Minimum distance from `0.5` required for a token to contribute.
    pub min_dev: f64,
    /// Maximum number of most-informative tokens combined.
    pub max_tokens: usize,
}

impl Default for BayesParams {
    fn default() -> Self {
        Self {
            prior: 0.40,
            strength: 1.0,
            min_dev: 0.1,
            max_tokens: 150,
        }
    }
}

/// Robinson-smoothed spam probability `f(w)` for one token, or `None` when untrained/unseen.
#[must_use]
pub fn token_probability(
    counts: TokenCounts,
    corpus: CorpusCounts,
    params: BayesParams,
) -> Option<f64> {
    if corpus.nspam == 0 || corpus.nham == 0 {
        return None;
    }
    let total = counts.spam.saturating_add(counts.ham);
    if total == 0 {
        return None;
    }
    let b = (f64::from(counts.spam) / f64::from(corpus.nspam)).min(1.0);
    let g = (f64::from(counts.ham) / f64::from(corpus.nham)).min(1.0);
    let denom = b + g;
    if denom == 0.0 {
        return None;
    }
    let raw = b / denom;
    let n_eff = f64::from(corpus.nspam.min(corpus.nham)) * denom;
    let smoothed = params.strength.mul_add(params.prior, n_eff * raw) / (params.strength + n_eff);
    Some(smoothed.clamp(PROB_EPS, 1.0 - PROB_EPS))
}

/// Score a slice of per-token counts using Robinson-Fisher combining.
/// Returns a value in `[0.0, 1.0]` (`0.5` when uncertain or untrained).
#[must_use]
pub fn score_token_counts(
    token_counts: &[TokenCounts],
    corpus: CorpusCounts,
    params: BayesParams,
) -> f64 {
    let probs: Vec<f64> = token_counts
        .iter()
        .filter_map(|&tc| token_probability(tc, corpus, params))
        .collect();
    combine_probabilities(&probs, params)
}

/// Combine per-token spam probabilities via Fisher's inverse chi-squared method.
#[must_use]
pub fn combine_probabilities(probs: &[f64], params: BayesParams) -> f64 {
    let mut clues: Vec<f64> = probs
        .iter()
        .copied()
        .filter(|&p| (p - 0.5).abs() >= params.min_dev)
        .collect();
    if clues.is_empty() {
        return 0.5;
    }
    clues.sort_unstable_by(|a, b| (b - 0.5).abs().total_cmp(&(a - 0.5).abs()));
    clues.truncate(params.max_tokens);

    let m = clues.len();
    let mut sum_ln_p = 0.0f64;
    let mut sum_ln_q = 0.0f64;
    for p in clues {
        let clamped = p.clamp(PROB_EPS, 1.0 - PROB_EPS);
        sum_ln_p += clamped.ln();
        sum_ln_q += (1.0 - clamped).ln();
    }
    let h = chi2q(-2.0 * sum_ln_p, 2 * m);
    let s = chi2q(-2.0 * sum_ln_q, 2 * m);
    ((1.0 + h - s) * 0.5).clamp(0.0, 1.0)
}

/// Upper-tail chi-squared probability `Q(chi2, df)` for even `df = 2m`.
/// Uses the exact finite Poisson sum evaluated in log space to avoid underflow.
#[must_use]
pub fn chi2q(chi2: f64, df: usize) -> f64 {
    let m = u32::try_from(df / 2).unwrap_or(u32::MAX);
    if m == 0 {
        return 0.0;
    }
    if chi2 <= 0.0 {
        return 1.0;
    }
    let t = chi2 * 0.5;
    let ln_t = t.ln();
    let mut log_term = -t;
    let mut sum = 0.0f64;
    for k in 0..m {
        if log_term > -745.0 {
            sum += log_term.exp();
        }
        log_term += ln_t - f64::from(k + 1).ln();
    }
    sum.clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chi2q_matches_exact_small_degrees_of_freedom() {
        // df = 2: Q(x, 2) = exp(-x/2)
        assert!((chi2q(2.0, 2) - (-1.0f64).exp()).abs() < 1e-12);
        // df = 4: Q(x, 4) = exp(-x/2) * (1 + x/2)
        let expected_df4 = (-2.0f64).exp() * 3.0;
        assert!((chi2q(4.0, 4) - expected_df4).abs() < 1e-12);
        // Large chi2 never underflows to NaN.
        let large = chi2q(2000.0, 300);
        assert!(large.is_finite() && (0.0..=1.0).contains(&large));
    }

    #[test]
    fn robinson_fisher_separates_spam_ham_and_mixed() {
        let params = BayesParams::default();
        let corpus = CorpusCounts {
            nspam: 100,
            nham: 1000,
        };
        let spam_toks = vec![TokenCounts { spam: 20, ham: 0 }; 8];
        let ham_toks = vec![TokenCounts { spam: 0, ham: 200 }; 8];
        let mut mixed = vec![TokenCounts { spam: 20, ham: 0 }; 5];
        mixed.extend(vec![TokenCounts { spam: 0, ham: 200 }; 5]);

        let p_spam = score_token_counts(&spam_toks, corpus, params);
        let p_ham = score_token_counts(&ham_toks, corpus, params);
        let p_mixed = score_token_counts(&mixed, corpus, params);

        assert!(p_spam > 0.99, "expected spam > 0.99, got {p_spam}");
        assert!(p_ham < 0.01, "expected ham < 0.01, got {p_ham}");
        assert!(
            (0.4..=0.6).contains(&p_mixed),
            "expected mixed near 0.5, got {p_mixed}"
        );
        assert!(
            (score_token_counts(&[], corpus, params) - 0.5).abs() < 1e-12,
            "empty tokens must return 0.5"
        );
    }

    #[test]
    fn token_probability_shrinks_rare_tokens_and_normalizes_imbalance() {
        let params = BayesParams {
            prior: 0.5,
            ..BayesParams::default()
        };
        let corpus = CorpusCounts {
            nspam: 100,
            nham: 10_000,
        };
        // Seen 10% in spam (10/100) and 10% in ham (1000/10000) -> neutral ~0.5
        let neutral = token_probability(
            TokenCounts {
                spam: 10,
                ham: 1000,
            },
            corpus,
            params,
        )
        .expect("prob");
        assert!((neutral - 0.5).abs() < 1e-6);

        // Single spam hit shrinks toward prior 0.5: (1*0.5 + 1*1.0)/2 = 0.75
        let rare = token_probability(TokenCounts { spam: 1, ham: 0 }, corpus, params).expect("prob");
        assert!((rare - 0.75).abs() < 1e-6);
    }
}
