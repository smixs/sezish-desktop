//! What a take has said so far, shown on the HUD while the user is still speaking.

/// Display only: it is never pasted or stored.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LiveText {
    /// Words the engine no longer changes.
    pub stable: String,
    /// Words it may still rewrite. Carries its own leading space, so the two halves
    /// concatenate as they are.
    pub tentative: String,
}

impl LiveText {
    pub fn is_empty(&self) -> bool {
        self.stable.is_empty() && self.tentative.is_empty()
    }

    /// `committed` text plus the newest reading of what follows it. The words the previous
    /// reading already had, from the start, count as settled.
    pub fn reading(committed: &str, previous: &str, current: &str) -> Self {
        let new: Vec<&str> = current.split_whitespace().collect();
        let agreed = previous
            .split_whitespace()
            .zip(&new)
            .take_while(|(old, new)| old == *new)
            .count();
        let settled = new[..agreed].join(" ");
        let stable = [committed, &settled]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        let rest = new[agreed..].join(" ");
        let tentative = if rest.is_empty() || stable.is_empty() {
            rest
        } else {
            format!(" {rest}")
        };
        Self { stable, tentative }
    }

    /// The last words that fit `limit` characters: the HUD shows one line, and a
    /// ten-minute take must not be laid out for it. Cuts at a word, keeps the halves.
    pub fn tail(&self, limit: usize) -> Self {
        let stable: Vec<char> = self.stable.chars().collect();
        let all: Vec<char> = stable
            .iter()
            .copied()
            .chain(self.tentative.chars())
            .collect();
        if all.len() <= limit {
            return self.clone();
        }
        let excess = all.len() - limit;
        let cut = all[excess..]
            .iter()
            .position(|&character| character == ' ')
            .map_or(excess, |space| excess + space + 1);
        let split = stable.len().max(cut);
        Self {
            stable: all[cut..split].iter().collect(),
            tentative: all[split..].iter().collect(),
        }
    }
}
