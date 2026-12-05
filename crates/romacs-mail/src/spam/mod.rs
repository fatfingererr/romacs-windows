//! Robinson-Fisher Naive Bayes spam classifier, `SQLite` token store, and training hooks.

pub mod bayes;
pub mod store;
pub mod tokenize;

pub use bayes::{BayesParams, CorpusCounts, TokenCounts};
pub use store::{
    SPAM_SCHEMA, SpamClass, TrainStats, classify_parsed, has_meta, is_known_correspondent,
    load_corpus_counts, record_sent_recipients, retrain_messages, train_initial,
};
pub use tokenize::{
    AUTH_FAIL_DKIM, AUTH_FAIL_DMARC, AUTH_FAIL_SPF, TokenInput, extract_addresses,
    extract_auth_fail, tokenize,
};

/// Scores at or above this threshold classify an incoming message as spam (`+spam -inbox`).
pub const SPAM_THRESHOLD: f64 = 0.9;

/// Classify a freshly parsed arrival against the `SQLite` Bayes tables using default parameters.
/// Returns `Ok(true)` if the message exceeds [`SPAM_THRESHOLD`].
///
/// # Errors
/// Returns `MailError::Db` on `SQLite` failure.
pub fn is_arrival_spam(
    conn: &rusqlite::Connection,
    parsed: &crate::mime::ParsedForIndex,
) -> Result<bool, crate::model::MailError> {
    Ok(classify_parsed(conn, parsed, BayesParams::default())?
        .is_some_and(|score| score >= SPAM_THRESHOLD))
}
