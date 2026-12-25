//! Which icons are on the bar, which behind the arrow, and in what order.
//! Remembered by program.

/// Icons on the bar before the arrow.
pub const ON_BAR: usize = 5;

/// What the person chose, by program.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Choice {
    /// The wanted order; programs not named come after, as they arrived.
    pub order: Vec<String>,
    /// Always behind the arrow.
    pub hidden: Vec<String>,
    /// Always on the bar.
    pub pinned: Vec<String>,
}

/// The places in `programs` (arrival order) that are on the bar and behind the
/// arrow, each in the order shown.
pub fn arrange(programs: &[&str], choice: &Choice) -> (Vec<usize>, Vec<usize>) {
    let mut all: Vec<usize> = (0..programs.len()).collect();
    let rank = |p: &str| {
        choice
            .order
            .iter()
            .position(|o| o == p)
            .unwrap_or(choice.order.len())
    };
    all.sort_by_key(|&i| rank(programs[i]));
    let has = |list: &[String], i: usize| list.iter().any(|p| p == programs[i]);
    let pinned = all.iter().filter(|&&i| has(&choice.pinned, i)).count();
    let mut free = ON_BAR.saturating_sub(pinned);
    let (mut bar, mut rest) = (Vec::new(), Vec::new());
    for i in all {
        if has(&choice.pinned, i) {
            bar.push(i);
        } else if !has(&choice.hidden, i) && free > 0 {
            free -= 1;
            bar.push(i);
        } else {
            rest.push(i);
        }
    }
    (bar, rest)
}

/// `moved` now stands where `target` stands, on the bar or behind the arrow as
/// `on_bar` says; `None` for the end of that part. `present` is every program
/// shown now, in the order shown.
pub fn place(
    choice: &mut Choice,
    present: &[&str],
    moved: &str,
    target: Option<&str>,
    on_bar: bool,
) {
    // The order of what is shown now, then what is remembered of others.
    let mut order: Vec<String> = Vec::new();
    for p in present
        .iter()
        .map(|p| (*p).to_owned())
        .chain(choice.order.iter().cloned())
    {
        if !order.contains(&p) {
            order.push(p);
        }
    }
    let from = order.iter().position(|p| p == moved);
    let to = target.and_then(|t| order.iter().position(|p| p == t));
    if let Some(from) = from {
        let item = order.remove(from);
        let at = match (to, target) {
            // Behind it when it moved forward, before it when it moved back.
            (Some(to), Some(_)) => to.min(order.len()),
            _ => order.len(),
        };
        order.insert(at, item);
    }
    order.truncate(200);
    choice.order = order;
    choice.hidden.retain(|p| p != moved);
    choice.pinned.retain(|p| p != moved);
    if on_bar {
        choice.pinned.push(moved.to_owned());
    } else {
        choice.hidden.push(moved.to_owned());
    }
}

/// A new order within one part, leaving what is pinned or hidden as it was.
pub fn swap(choice: &mut Choice, present: &[&str], moved: &str, target: &str) {
    let (hidden, pinned) = (choice.hidden.clone(), choice.pinned.clone());
    place(choice, present, moved, Some(target), true);
    choice.hidden = hidden;
    choice.pinned = pinned;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names<'a>(p: &[&'a str], at: &[usize]) -> Vec<&'a str> {
        at.iter().map(|&i| p[i]).collect()
    }

    #[test]
    fn the_first_five_are_on_the_bar() {
        let p = ["a", "b", "c", "d", "e", "f", "g"];
        let (bar, rest) = arrange(&p, &Choice::default());
        assert_eq!(names(&p, &bar), ["a", "b", "c", "d", "e"]);
        assert_eq!(names(&p, &rest), ["f", "g"]);
        let (bar, rest) = arrange(&p[..3], &Choice::default());
        assert_eq!((bar.len(), rest.len()), (3, 0));
    }

    #[test]
    fn order_and_choices_are_followed() {
        let p = ["a", "b", "c", "d", "e", "f", "g"];
        let choice = Choice {
            order: vec!["g".into(), "c".into()],
            hidden: vec!["a".into()],
            pinned: vec!["f".into()],
        };
        let (bar, rest) = arrange(&p, &choice);
        assert_eq!(names(&p, &bar), ["g", "c", "b", "d", "f"]);
        assert_eq!(names(&p, &rest), ["a", "e"]);
        // All pinned stay, even more than five.
        let many = Choice {
            pinned: p.iter().map(|s| (*s).to_owned()).collect(),
            ..Choice::default()
        };
        assert_eq!(arrange(&p, &many).0.len(), 7);
    }

    #[test]
    fn dragging_moves_and_changes_the_part() {
        let p = ["a", "b", "c"];
        let mut choice = Choice::default();
        swap(&mut choice, &p, "c", "a");
        assert_eq!(choice.order, ["c", "a", "b"]);
        assert!(choice.hidden.is_empty() && choice.pinned.is_empty());
        // `present` is always the order that is shown.
        place(&mut choice, &["c", "a", "b"], "a", None, false);
        assert_eq!(choice.hidden, ["a"]);
        let (bar, rest) = arrange(&p, &choice);
        assert_eq!(names(&p, &bar), ["c", "b"]);
        assert_eq!(names(&p, &rest), ["a"]);
        place(&mut choice, &p, "a", Some("c"), true);
        assert_eq!(choice.pinned, ["a"]);
        assert!(choice.hidden.is_empty());
        // What is remembered of programs not running stays.
        choice.order.push("gone".into());
        swap(&mut choice, &p, "b", "c");
        assert!(choice.order.contains(&"gone".to_owned()));
    }
}
