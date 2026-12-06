//! Pure recursive-descent parser for the notmuch query language subset.

use crate::model::MailError;

/// Parsed query AST.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    /// `*`: match all (subject to default excluded tags).
    All,
    /// Single leaf predicate.
    Term(Term),
    /// Conjunction of two or more expressions.
    And(Vec<Expr>),
    /// Disjunction of two or more expressions.
    Or(Vec<Expr>),
    /// Logical negation.
    Not(Box<Expr>),
}

/// Leaf query term.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Term {
    /// `tag:T`
    Tag(String),
    /// `from:A`
    From(String),
    /// `to:A`
    To(String),
    /// `subject:W`
    Subject(String),
    /// `date:R`
    Date(String),
    /// `folder:F`
    Folder(String),
    /// `id:MESSAGE-ID`
    Id(String),
    /// `thread:N`
    Thread(i64),
    /// Unquoted free word.
    Text(String),
    /// `"quoted phrase"`.
    Phrase(String),
}

impl Expr {
    /// The words and phrases a match shows in a message's text: free
    /// words, quoted phrases and `subject:` values, outside any `not`,
    /// lowercased, in query order, each once.  A trailing `*` stays: the
    /// word is a prefix.
    #[must_use]
    pub fn text_terms(&self) -> Vec<String> {
        let mut out = Vec::new();
        self.collect_text_terms(&mut out);
        out
    }

    fn collect_text_terms(&self, out: &mut Vec<String>) {
        match self {
            Self::Term(Term::Text(w) | Term::Phrase(w) | Term::Subject(w)) => {
                let term = w.to_lowercase();
                if term.chars().any(char::is_alphanumeric) && !out.contains(&term) {
                    out.push(term);
                }
            }
            Self::And(items) | Self::Or(items) => items.iter().for_each(|e| e.collect_text_terms(out)),
            Self::All | Self::Not(_) | Self::Term(_) => {}
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    LParen,
    RParen,
    And,
    Or,
    Not,
    Star,
    Word(String),
    Quoted(String),
    Prefixed { key: String, value: String, negated: bool },
}

/// Parse a query string into an `Expr`.
///
/// # Errors
/// Returns `MailError::Query` on syntax errors, unclosed quotes/parentheses, or invalid terms.
pub fn parse_query(input: &str) -> Result<Expr, MailError> {
    let tokens = tokenize(input)?;
    if tokens.is_empty() {
        return Err(MailError::Query("empty query".into()));
    }
    let mut parser = Parser { tokens, pos: 0 };
    let expr = parser.parse_or()?;
    if parser.pos < parser.tokens.len() {
        return Err(MailError::Query(format!(
            "unexpected token at end of query: {:?}",
            parser.tokens[parser.pos]
        )));
    }
    Ok(expr)
}

fn tokenize(input: &str) -> Result<Vec<Token>, MailError> {
    let mut tokens = Vec::new();
    let bytes = input.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        match bytes[i] {
            b'(' => {
                tokens.push(Token::LParen);
                i += 1;
            }
            b')' => {
                tokens.push(Token::RParen);
                i += 1;
            }
            b'"' => {
                let (quoted, next) = read_quoted(input, i)?;
                tokens.push(Token::Quoted(quoted));
                i = next;
            }
            _ => {
                let (tok, next) = read_word_or_prefix(input, i)?;
                tokens.push(tok);
                i = next;
            }
        }
    }
    Ok(tokens)
}

fn read_quoted(input: &str, start: usize) -> Result<(String, usize), MailError> {
    let mut out = String::new();
    let mut chars = input[start + 1..].char_indices();
    while let Some((off, ch)) = chars.next() {
        match ch {
            '"' => return Ok((out, start + 1 + off + 1)),
            '\\' => {
                if let Some((_, esc)) = chars.next() {
                    out.push(esc);
                } else {
                    return Err(MailError::Query("unterminated escape in quoted string".into()));
                }
            }
            _ => out.push(ch),
        }
    }
    Err(MailError::Query("unterminated quoted string".into()))
}

fn read_word_or_prefix(input: &str, start: usize) -> Result<(Token, usize), MailError> {
    let rest = &input[start..];
    let mut end = 0;
    let bytes = rest.as_bytes();
    while end < bytes.len() && !matches!(bytes[end], b' ' | b'\t' | b'\n' | b'\r' | b'(' | b')' | b'"') {
        end += 1;
    }
    let word = &rest[..end];
    if let Some(colon) = word.find(':') {
        let raw_key = &word[..colon];
        let (negated, key_str) = match raw_key.strip_prefix('-') {
            Some(k) => (true, k),
            None => (false, raw_key),
        };
        let key = key_str.to_ascii_lowercase();
        if is_known_prefix(&key) {
            let after_colon = start + colon + 1;
            let (value, next) = if input.as_bytes().get(after_colon) == Some(&b'"') {
                read_quoted(input, after_colon)?
            } else {
                (rest[colon + 1..end].to_owned(), start + end)
            };
            return Ok((Token::Prefixed { key, value, negated }, next));
        }
    }
    let tok = classify_word(word);
    Ok((tok, start + end))
}

fn classify_word(word: &str) -> Token {
    if word == "*" {
        return Token::Star;
    }
    match word.to_ascii_lowercase().as_str() {
        "and" => Token::And,
        "or" => Token::Or,
        "not" => Token::Not,
        _ => Token::Word(word.to_owned()),
    }
}

fn is_known_prefix(key: &str) -> bool {
    matches!(
        key,
        "tag" | "is" | "from" | "to" | "subject" | "date" | "folder" | "id" | "thread"
    )
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<Token> {
        if self.pos < self.tokens.len() {
            let tok = self.tokens[self.pos].clone();
            self.pos += 1;
            Some(tok)
        } else {
            None
        }
    }

    fn parse_or(&mut self) -> Result<Expr, MailError> {
        let mut items = vec![self.parse_and()?];
        while matches!(self.peek(), Some(Token::Or)) {
            self.pos += 1;
            items.push(self.parse_and()?);
        }
        Ok(if items.len() == 1 {
            items.remove(0)
        } else {
            Expr::Or(items)
        })
    }

    fn parse_and(&mut self) -> Result<Expr, MailError> {
        let mut items = vec![self.parse_not()?];
        loop {
            if matches!(self.peek(), Some(Token::And)) {
                self.pos += 1;
                items.push(self.parse_not()?);
            } else if self.starts_primary() {
                items.push(self.parse_not()?);
            } else {
                break;
            }
        }
        Ok(if items.len() == 1 {
            items.remove(0)
        } else {
            Expr::And(items)
        })
    }

    fn starts_primary(&self) -> bool {
        matches!(
            self.peek(),
            Some(
                Token::LParen
                    | Token::Not
                    | Token::Star
                    | Token::Word(_)
                    | Token::Quoted(_)
                    | Token::Prefixed { .. }
            )
        )
    }

    fn parse_not(&mut self) -> Result<Expr, MailError> {
        if matches!(self.peek(), Some(Token::Not)) {
            self.pos += 1;
            let inner = self.parse_not()?;
            return Ok(Expr::Not(Box::new(inner)));
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> Result<Expr, MailError> {
        let Some(tok) = self.next() else {
            return Err(MailError::Query("unexpected end of query".into()));
        };
        match tok {
            Token::LParen => {
                let inner = self.parse_or()?;
                if !matches!(self.next(), Some(Token::RParen)) {
                    return Err(MailError::Query("missing closing ')'".into()));
                }
                Ok(inner)
            }
            Token::Star => Ok(Expr::All),
            Token::Word(w) => Ok(Expr::Term(Term::Text(w))),
            Token::Quoted(p) => Ok(Expr::Term(Term::Phrase(p))),
            Token::Prefixed { key, value, negated } => {
                let term = build_prefixed_term(&key, value)?;
                let expr = Expr::Term(term);
                Ok(if negated { Expr::Not(Box::new(expr)) } else { expr })
            }
            other => Err(MailError::Query(format!("unexpected token in query: {other:?}"))),
        }
    }
}

fn build_prefixed_term(key: &str, value: String) -> Result<Term, MailError> {
    if value.is_empty() && key != "folder" {
        return Err(MailError::Query(format!("missing value for {key}:")));
    }
    match key {
        "tag" | "is" => Ok(Term::Tag(value)),
        "from" => Ok(Term::From(value)),
        "to" => Ok(Term::To(value)),
        "subject" => Ok(Term::Subject(value)),
        "date" => Ok(Term::Date(value)),
        "folder" => Ok(Term::Folder(value.trim_matches('/').to_owned())),
        "id" => Ok(Term::Id(
            value.trim_matches(|c| c == '<' || c == '>').to_owned(),
        )),
        "thread" => {
            let trimmed = value.trim_start_matches('0');
            let n = if trimmed.is_empty() {
                0
            } else {
                value
                    .parse::<i64>()
                    .map_err(|_| MailError::Query(format!("invalid thread id: {value}")))?
            };
            Ok(Term::Thread(n))
        }
        _ => Err(MailError::Query(format!("unknown prefix: {key}:"))),
    }
}
