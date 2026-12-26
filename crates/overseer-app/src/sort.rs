use overseer_core::Player;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Direction {
    Up,
    Down,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Sort {
    pub(crate) column: Option<String>,
    pub(crate) direction: Option<Direction>,
}

impl Sort {
    pub(crate) fn clicked(&mut self, column: &str) {
        if self.column.as_deref() != Some(column) {
            self.column = Some(column.to_owned());
            self.direction = Some(Direction::Down);
        } else if self.direction == Some(Direction::Down) {
            self.direction = Some(Direction::Up);
        } else {
            self.column = None;
            self.direction = None;
        }
    }

    pub(crate) fn arrow(&self, column: &str) -> Option<Direction> {
        if self.column.as_deref() == Some(column) {
            self.direction
        } else {
            None
        }
    }
}

fn key_of(column: &str, player: &Player) -> Option<f64> {
    // The backend sends 0 for an unranked tier and for a level nobody knows.
    let ranked = |tier: Option<u32>| tier.filter(|t| *t >= 3);
    match column {
        "rank" => ranked(player.rank_tier).map(f64::from),
        "rr" => crate::board::rr(player).map(|r| r as f64),
        "peak" => ranked(player.peak_rank_tier).map(f64::from),
        "k/d" if crate::board::few_games(player) => None,
        "k/d" => player.kd,
        "games" => player.kd.map(|_| player.form.len() as f64),
        "hs" => player.hs_pct,
        "win" => player.win_rate,
        "map" => player.map_win_rate.as_ref().and_then(|m| m.win_rate),
        "met" => Some(f64::from(player.met())),
        "lvl" => player.level.filter(|l| *l > 0).map(f64::from),
        "last 5" => (!player.form.is_empty()).then(|| wins(player)),
        _ => None,
    }
}

const LAST: usize = 5;

fn wins(player: &Player) -> f64 {
    let won = player
        .form
        .iter()
        .take(LAST)
        .filter(|r| matches!(r.chars().next(), Some('W' | 'w')))
        .count();
    won as f64
}

pub(crate) fn apply(players: &mut [&Player], sort: &Sort) {
    let (Some(column), Some(direction)) = (sort.column.as_deref(), sort.direction) else {
        return;
    };
    players.sort_by(|a, b| order(key_of(column, a), key_of(column, b), direction));
}

fn order(a: Option<f64>, b: Option<f64>, direction: Direction) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let natural = match (a, b) {
        (None, None) => return Ordering::Equal,
        (None, _) => return Ordering::Greater,
        (_, None) => return Ordering::Less,
        (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(Ordering::Equal),
    };
    if direction == Direction::Down {
        natural.reverse()
    } else {
        natural
    }
}

#[cfg(test)]
mod tests {
    use overseer_core::Player;

    use super::{Direction, Sort, apply, key_of};

    fn player(name: &str, kd: Option<f64>, level: Option<u32>) -> Player {
        Player {
            name: Some(name.to_owned()),
            agent: Some("KAY/O".to_owned()),
            kd,
            level,
            ..Player::default()
        }
    }

    #[test]
    fn what_the_row_draws_as_a_dash_is_missing() {
        let blank = Player {
            rank_tier: Some(0),
            peak_rank_tier: Some(0),
            rr: Some(0),
            level: Some(0),
            ..Player::default()
        };
        for column in ["rank", "rr", "peak", "lvl", "last 5"] {
            assert_eq!(key_of(column, &blank), None, "{column}");
        }
        assert_eq!(key_of("met", &blank), Some(0.0), "never met is a real 0");
    }

    #[test]
    fn last_5_counts_the_newest_five() {
        let form = |results: &str| Player {
            form: results.chars().map(String::from).collect(),
            ..Player::default()
        };
        assert_eq!(key_of("last 5", &form("LLLLLWWWWW")), Some(0.0));
        assert_eq!(key_of("last 5", &form("WLWLWLLL")), Some(3.0));
    }

    #[test]
    fn missing_values_sort_last_both_ways() {
        let alice = player("Alice#EU", Some(1.5), Some(40));
        let nobody = player("Nobody#EU", None, None);
        let bob = player("Bob#EU", Some(0.8), Some(300));
        for direction in [Direction::Up, Direction::Down] {
            let mut list = vec![&nobody, &alice, &bob];
            let sort = Sort {
                column: Some("k/d".to_owned()),
                direction: Some(direction),
            };
            apply(&mut list, &sort);
            assert_eq!(
                list.last().and_then(|p| p.name.as_deref()),
                Some("Nobody#EU"),
                "{direction:?} put a missing value somewhere other than last"
            );
        }
    }
}
