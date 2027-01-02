//! Custom build: the language the backtest's coach speaks, chosen apart from the interface's. Its
//! words are written in both languages where they are said ([`say`]).

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    Italian,
    English,
}

impl Language {
    pub const ALL: [Self; 2] = [Self::Italian, Self::English];

    /// Its own name for itself.
    pub fn name(self) -> &'static str {
        match self {
            Self::Italian => "Italiano",
            Self::English => "English",
        }
    }

    pub fn say<T>(self, italian: T, english: T) -> T {
        match self {
            Self::Italian => italian,
            Self::English => english,
        }
    }
}

/// `format!` in the language given: the Italian, then the English, over the same arguments.
macro_rules! say {
    ($language:expr, $italian:literal, $english:literal $(, $argument:expr)* $(,)?) => {
        match $language {
            $crate::backtest::language::Language::Italian => format!($italian $(, $argument)*),
            $crate::backtest::language::Language::English => format!($english $(, $argument)*),
        }
    };
}
pub(crate) use say;
