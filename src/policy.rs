//! Решает, какие фоновые вкладки заморозить, а какие выгрузить. Чистая логика без Windows,
//! поэтому проверяется обычными тестами.
//!
//! Заморозка останавливает скрипты и таймеры, но хранит страницу: возврат мгновенный.
//! Выгрузка освобождает всю память вкладки: при возврате страница грузится заново.

use std::time::Duration;

/// Как часто проверять память и защищённые вкладки, пока есть живой фон.
const RECHECK: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, PartialEq)]
pub struct Limits {
    pub freeze: Option<Duration>,
    pub unload: Option<Duration>,
    /// При какой занятости памяти компьютера (в процентах) выгружать самые старые вкладки.
    pub pressure: u32,
    /// Сколько живых фоновых вкладок держать.
    pub keep: usize,
}

pub fn limits(mode: &str, game: bool, sleep_minutes: u32) -> Limits {
    let secs = |s| Some(Duration::from_secs(s));
    let user = (sleep_minutes > 0).then(|| Duration::from_secs(sleep_minutes as u64 * 60));
    if game || mode == "game" {
        return Limits { freeze: secs(0), unload: secs(30), pressure: 70, keep: 1 };
    }
    match mode {
        "max" => Limits { freeze: None, unload: user.map(|u| u * 4), pressure: 92, keep: usize::MAX },
        "memory" => Limits { freeze: secs(10), unload: secs(120), pressure: 75, keep: 3 },
        // Четыре последние вкладки остаются под рукой, остальные не занимают память.
        _ => Limits { freeze: secs(20), unload: user, pressure: 80, keep: 4 },
    }
}

#[derive(Debug, Clone)]
pub struct Candidate {
    pub id: u32,
    pub hidden: Duration,
    pub frozen: bool,
    pub can_freeze: bool,
    pub can_unload: bool,
}

#[derive(Debug, PartialEq)]
pub enum Action {
    Freeze(u32),
    Unload(u32),
}

/// Действия и время до следующей проверки. `None` значит, что будить программу незачем.
pub fn decide(limits: &Limits, memory: u32, tabs: &[Candidate]) -> (Vec<Action>, Option<Duration>) {
    let mut actions = vec![];
    let mut next: Option<Duration> = None;
    let mut sooner = |d: Duration| next = Some(next.map_or(d, |n| n.min(d)));

    let mut order: Vec<&Candidate> = tabs.iter().collect();
    order.sort_by_key(|t| std::cmp::Reverse(t.hidden));

    let mut extra = tabs.len().saturating_sub(limits.keep);
    let mut pressed = memory >= limits.pressure;
    for tab in order {
        let expired = limits.unload.is_some_and(|u| tab.hidden >= u);
        if tab.can_unload && (expired || extra > 0 || pressed) {
            // При нехватке памяти выгружаем по одной и смотрим, помогло ли.
            if !expired && extra == 0 {
                pressed = false;
                sooner(Duration::from_secs(3));
            }
            extra = extra.saturating_sub(1);
            actions.push(Action::Unload(tab.id));
            continue;
        }
        sooner(RECHECK);
        if let Some(limit) = limits.unload.filter(|_| tab.can_unload) {
            sooner(limit.saturating_sub(tab.hidden));
        }
        if tab.frozen {
            continue;
        }
        match limits.freeze {
            Some(limit) if tab.hidden >= limit && tab.can_freeze => actions.push(Action::Freeze(tab.id)),
            Some(limit) if tab.hidden < limit => sooner(limit - tab.hidden),
            _ => {}
        }
    }
    (actions, next)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(id: u32, hidden: u64) -> Candidate {
        Candidate { id, hidden: Duration::from_secs(hidden), frozen: false, can_freeze: true, can_unload: true }
    }

    #[test]
    fn no_background_means_no_wakeups() {
        assert_eq!(decide(&limits("balanced", false, 15), 99, &[]), (vec![], None));
    }

    #[test]
    fn balanced_freezes_then_unloads() {
        let l = limits("balanced", false, 15);
        assert_eq!(decide(&l, 50, &[tab(1, 5)]).0, vec![]);
        assert_eq!(decide(&l, 50, &[tab(1, 15)]).1, Some(Duration::from_secs(5)));
        assert_eq!(decide(&l, 50, &[tab(1, 61)]).0, vec![Action::Freeze(1)]);
        assert_eq!(decide(&l, 50, &[tab(1, 901)]).0, vec![Action::Unload(1)]);
        assert_eq!(decide(&limits("balanced", false, 0), 50, &[tab(1, 9999)]).0, vec![Action::Freeze(1)]);
    }

    #[test]
    fn protected_tabs_survive_everything() {
        let mut t = tab(1, 99_999);
        (t.can_freeze, t.can_unload) = (false, false);
        for mode in ["max", "balanced", "memory", "game"] {
            assert_eq!(decide(&limits(mode, true, 5), 100, &[t.clone()]).0, vec![], "{mode}");
        }
    }

    #[test]
    fn pressure_unloads_oldest_first_one_at_a_time() {
        let l = limits("balanced", false, 15);
        let (actions, next) = decide(&l, 90, &[tab(1, 10), tab(2, 50), tab(3, 15)]);
        assert_eq!(actions, vec![Action::Unload(2)]);
        assert_eq!(next, Some(Duration::from_secs(3)));
    }

    #[test]
    fn balanced_keeps_four_even_with_free_memory() {
        let tabs: Vec<_> = (1..=6).map(|i| tab(i, i as u64)).collect();
        let actions = decide(&limits("balanced", false, 15), 10, &tabs).0;
        assert_eq!(actions, vec![Action::Unload(6), Action::Unload(5)]);
    }

    #[test]
    fn memory_mode_keeps_three_newest() {
        let tabs: Vec<_> = (1..=6).map(|i| tab(i, i as u64)).collect();
        let actions = decide(&limits("memory", false, 15), 10, &tabs).0;
        assert_eq!(actions, vec![Action::Unload(6), Action::Unload(5), Action::Unload(4)]);
    }

    #[test]
    fn max_mode_never_freezes() {
        assert_eq!(decide(&limits("max", false, 15), 50, &[tab(1, 3000)]).0, vec![]);
    }
}
