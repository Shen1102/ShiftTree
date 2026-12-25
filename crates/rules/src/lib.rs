//! Cleanup Rules and Suggestions, and the Protected Paths no delete may touch.

mod cleanup;
mod leftovers;
mod protected;

pub use cleanup::{
    Picks, Risk, Rule, RuleError, RuleGroup, RuleSet, Suggestion, Summary, Vars, picked, suggest,
    summarize,
};
pub use leftovers::{Installed, leftovers};
pub use protected::{Places, Protected, Verdict};
