//! Find in the scrollback.

use alacritty_terminal::{
    Term,
    grid::Dimensions,
    index::{Column, Direction, Line, Point},
    term::search::{Match, RegexIter, RegexSearch},
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    pub match_case: bool,
    pub whole_word: bool,
    pub regex: bool,
}

/// Most matches kept at once.
pub const LIMIT: usize = 10_000;

impl Query {
    pub fn compile(&self) -> Result<Option<RegexSearch>, String> {
        if self.text.is_empty() {
            return Ok(None);
        }
        if self.text.len() > 1000 {
            return Err("Too long".into());
        }
        let body = if self.regex {
            // Refused here so that the message is readable.
            regex::Regex::new(&self.text).map_err(|_| "Not a valid pattern".to_string())?;
            self.text.clone()
        } else {
            regex::escape(&self.text)
        };
        let case = if self.match_case { "(?-i)" } else { "(?i)" };
        RegexSearch::new(&format!("{case}(?:{body})"))
            .map(Some)
            .map_err(|_| "Pattern is too complex".into())
    }
}

fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn is_whole_word<T>(term: &Term<T>, m: &Match) -> bool {
    let grid = term.grid();
    let last = grid.columns() - 1;
    let before =
        (m.start().column.0 > 0).then(|| grid[m.start().line][Column(m.start().column.0 - 1)].c);
    let after =
        (m.end().column.0 < last).then(|| grid[m.end().line][Column(m.end().column.0 + 1)].c);
    !before.is_some_and(word) && !after.is_some_and(word)
}

/// All matches, oldest first.
pub fn find_all<T>(term: &Term<T>, query: &Query) -> Result<Vec<Match>, String> {
    let Some(mut regex) = query.compile()? else {
        return Ok(Vec::new());
    };
    let start = Point::new(term.topmost_line(), Column(0));
    let end = Point::new(Line(term.screen_lines() as i32 - 1), term.last_column());
    Ok(
        RegexIter::new(start, end, Direction::Right, term, &mut regex)
            .filter(|m| !query.whole_word || is_whole_word(term, m))
            .take(LIMIT)
            .collect(),
    )
}
