//! Robinson-Fisher Naive Bayes spam classifier, `SQLite` token store, and training hooks.

pub mod bayes;
pub mod store;
pub mod tokenize;

pub use bayes::{CorpusCounts, TokenCounts};
pub use store::{
    SPAM_SCHEMA, SpamClass, TrainStats, TrainedModel, apply_trained_model, build_training_model,
    classify_parsed, load_corpus_counts, needs_auto_train, record_sent_recipients,
    retrain_messages, train_initial,
};
pub use tokenize::{AUTH_FAIL_DKIM, AUTH_FAIL_DMARC, AUTH_FAIL_SPF, extract_addresses, tokenize};

/// Scores at or above this threshold classify incoming inbox mail as spam (`+spam -inbox`).
pub const SPAM_THRESHOLD: f64 = 0.9;

/// Classify a freshly parsed arrival against the `SQLite` Bayes tables.
///
/// # Errors
/// Returns `MailError::Db` on `SQLite` failure.
pub fn is_arrival_spam(
    conn: &rusqlite::Connection,
    parsed: &crate::mime::ParsedForIndex,
) -> Result<bool, crate::model::MailError> {
    Ok(classify_parsed(conn, parsed)?.is_some_and(|score| score >= SPAM_THRESHOLD))
}
