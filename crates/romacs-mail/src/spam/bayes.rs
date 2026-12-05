//! Pure Robinson-Fisher Naive Bayes scoring (`SpamBayes` / `bogofilter` style).

const PRIOR: f64 = 0.40;
const STRENGTH: f64 = 1.0;
const MIN_DEV: f64 = 0.1;
const MAX_TOKENS: usize = 150;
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

/// Robinson-smoothed spam probability `f(w)` for one token, or `None` when untrained/unseen.
#[must_use]
pub fn token_probability(counts: TokenCounts, corpus: CorpusCounts) -> Option<f64> {
    if corpus.nspam == 0 || corpus.nham == 0 || (counts.spam == 0 && counts.ham == 0) {
        return None;
    }
    let b = (f64::from(counts.spam) / f64::from(corpus.nspam)).min(1.0);
    let g = (f64::from(counts.ham) / f64::from(corpus.nham)).min(1.0);
    let denom = b + g;
    if denom == 0.0 {
        return None;
    }
    let n_eff = f64::from(corpus.nspam.min(corpus.nham)) * denom;
    let smoothed = STRENGTH.mul_add(PRIOR, n_eff * (b / denom)) / (STRENGTH + n_eff);
    Some(smoothed.clamp(PROB_EPS, 1.0 - PROB_EPS))
}

/// Combine per-token counts via Robinson smoothing and Fisher's inverse chi-squared method.
#[must_use]
pub fn combine_probabilities(token_counts: &[TokenCounts], corpus: CorpusCounts) -> f64 {
    let mut clues: Vec<f64> = token_counts
        .iter()
        .filter_map(|&tc| token_probability(tc, corpus))
        .filter(|&p| (p - 0.5).abs() >= MIN_DEV)
        .collect();
    if clues.is_empty() {
        return 0.5;
    }
    clues.sort_unstable_by(|a, b| (b - 0.5).abs().total_cmp(&(a - 0.5).abs()));
    clues.truncate(MAX_TOKENS);
    let df = 2 * clues.len();
    let h = chi2q(-2.0 * clues.iter().map(|&p| p.ln()).sum::<f64>(), df);
    let s = chi2q(-2.0 * clues.iter().map(|&p| (1.0 - p).ln()).sum::<f64>(), df);
    ((1.0 + h - s) * 0.5).clamp(0.0, 1.0)
}

/// Upper-tail chi-squared probability `Q(chi2, df)` for even `df = 2m`, in log space.
#[must_use]
pub fn chi2q(chi2: f64, df: usize) -> f64 {
    let m = u32::try_from(df / 2).unwrap_or(u32::MAX);
    if m == 0 { return 0.0; }
    if chi2 <= 0.0 { return 1.0; }
    let t = chi2 * 0.5;
    let (ln_t, mut log_term, mut sum) = (t.ln(), -t, 0.0f64);
    for k in 0..m {
        if log_term > -745.0 { sum += log_term.exp(); }
        log_term += ln_t - f64::from(k + 1).ln();
    }
    sum.clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chi2q_matches_exact_small_degrees_of_freedom() {
        assert!((chi2q(2.0, 2) - (-1.0f64).exp()).abs() < 1e-12);
        assert!((chi2q(4.0, 4) - (-2.0f64).exp() * 3.0).abs() < 1e-12);
        let large = chi2q(2000.0, 300);
        assert!(large.is_finite() && (0.0..=1.0).contains(&large));
    }

    #[test]
    fn robinson_fisher_separates_spam_ham_and_mixed() {
        let corpus = CorpusCounts { nspam: 100, nham: 1000 };
        let spam_toks = vec![TokenCounts { spam: 20, ham: 0 }; 8];
        let ham_toks = vec![TokenCounts { spam: 0, ham: 200 }; 8];
        let mut mixed = vec![TokenCounts { spam: 20, ham: 0 }; 5];
        mixed.extend(vec![TokenCounts { spam: 0, ham: 200 }; 5]);

        assert!(combine_probabilities(&spam_toks, corpus) > 0.99);
        assert!(combine_probabilities(&ham_toks, corpus) < 0.01);
        assert!((0.4..=0.6).contains(&combine_probabilities(&mixed, corpus)));
        assert!((combine_probabilities(&[], corpus) - 0.5).abs() < 1e-12);
    }

    #[test]
    fn token_probability_shrinks_rare_tokens_and_normalizes_imbalance() {
        let corpus = CorpusCounts { nspam: 100, nham: 10_000 };
        let neutral = token_probability(TokenCounts { spam: 10, ham: 1000 }, corpus).expect("p");
        assert!((neutral - 0.5).abs() < 0.01);
        let rare = token_probability(TokenCounts { spam: 1, ham: 0 }, corpus).expect("p");
        assert!((rare - 0.70).abs() < 1e-6);
    }
}
