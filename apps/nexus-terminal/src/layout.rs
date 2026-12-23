//! Tabs, split panes and the closed-tab history. No widgets here.

use serde::Serialize;

pub type PaneId = u64;
pub type TabId = u64;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum Node<L = PaneId> {
    Leaf(L),
    Split {
        side_by_side: bool,
        first: Box<Node<L>>,
        second: Box<Node<L>>,
    },
}

impl<L> Node<L> {
    /// `map` for leaves that are not copied.
    pub fn map_ref<T>(&self, f: &mut impl FnMut(&L) -> T) -> Node<T> {
        match self {
            Self::Leaf(l) => Node::Leaf(f(l)),
            Self::Split {
                side_by_side,
                first,
                second,
            } => Node::Split {
                side_by_side: *side_by_side,
                first: Box::new(first.map_ref(f)),
                second: Box::new(second.map_ref(f)),
            },
        }
    }
}

impl<L: Copy + PartialEq> Node<L> {
    pub fn leaves(&self) -> Vec<L> {
        match self {
            Self::Leaf(l) => vec![*l],
            Self::Split { first, second, .. } => {
                let mut v = first.leaves();
                v.extend(second.leaves());
                v
            }
        }
    }

    pub fn split(&mut self, at: L, new: L, side_by_side: bool) -> bool {
        match self {
            Self::Leaf(l) if *l == at => {
                *self = Self::Split {
                    side_by_side,
                    first: Box::new(Self::Leaf(at)),
                    second: Box::new(Self::Leaf(new)),
                };
                true
            }
            Self::Leaf(_) => false,
            Self::Split { first, second, .. } => {
                first.split(at, new, side_by_side) || second.split(at, new, side_by_side)
            }
        }
    }

    /// The tree without `gone`; `None` when nothing is left.
    pub fn without(self, gone: L) -> Option<Self> {
        match self {
            Self::Leaf(l) => (l != gone).then_some(Self::Leaf(l)),
            Self::Split {
                side_by_side,
                first,
                second,
            } => match (first.without(gone), second.without(gone)) {
                (Some(a), Some(b)) => Some(Self::Split {
                    side_by_side,
                    first: Box::new(a),
                    second: Box::new(b),
                }),
                (a, b) => a.or(b),
            },
        }
    }

    pub fn map<T>(&self, f: &mut impl FnMut(L) -> T) -> Node<T> {
        match self {
            Self::Leaf(l) => Node::Leaf(f(*l)),
            Self::Split {
                side_by_side,
                first,
                second,
            } => Node::Split {
                side_by_side: *side_by_side,
                first: Box::new(first.map(f)),
                second: Box::new(second.map(f)),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tab {
    pub id: TabId,
    pub root: Node,
    pub focus: PaneId,
    /// A name the user gave it.
    pub name: Option<String>,
    pub pinned: bool,
}

impl Tab {
    pub fn new(id: TabId, pane: PaneId) -> Self {
        Self {
            id,
            root: Node::Leaf(pane),
            focus: pane,
            name: None,
            pinned: false,
        }
    }

    pub fn split(&mut self, new: PaneId, side_by_side: bool) {
        if self.root.split(self.focus, new, side_by_side) {
            self.focus = new;
        }
    }

    /// `false` when the last pane went, so the tab should too.
    pub fn close_pane(&mut self, pane: PaneId) -> bool {
        let before = self.root.leaves();
        let at = before.iter().position(|&p| p == pane).unwrap_or(0);
        match self.root.clone().without(pane) {
            Some(root) => {
                self.root = root;
                if self.focus == pane {
                    let left = self.root.leaves();
                    self.focus = left[at.min(left.len() - 1)];
                }
                true
            }
            None => false,
        }
    }

    pub fn next_pane(&mut self) {
        let all = self.root.leaves();
        let at = all.iter().position(|&p| p == self.focus).unwrap_or(0);
        self.focus = all[(at + 1) % all.len()];
    }
}

#[derive(Debug, Clone, Default)]
pub struct Tabs {
    pub list: Vec<Tab>,
    pub active: usize,
}

impl Tabs {
    pub fn current(&self) -> Option<&Tab> {
        self.list.get(self.active)
    }

    pub fn current_mut(&mut self) -> Option<&mut Tab> {
        self.list.get_mut(self.active)
    }

    pub fn index_of(&self, id: TabId) -> Option<usize> {
        self.list.iter().position(|t| t.id == id)
    }

    pub fn of_pane(&self, pane: PaneId) -> Option<usize> {
        self.list
            .iter()
            .position(|t| t.root.leaves().contains(&pane))
    }

    fn pinned(&self) -> usize {
        self.list.iter().take_while(|t| t.pinned).count()
    }

    /// Add at the end, or beside the current tab, and show it.
    pub fn add(&mut self, tab: Tab, after_current: bool) {
        let at = if after_current && !self.list.is_empty() {
            self.active + 1
        } else {
            self.list.len()
        };
        let at = if tab.pinned {
            at.min(self.pinned())
        } else {
            at.max(self.pinned())
        };
        self.list.insert(at, tab);
        self.active = at;
    }

    /// Take a tab out, keeping the shown one steady.
    pub fn remove(&mut self, index: usize) -> Option<Tab> {
        if index >= self.list.len() {
            return None;
        }
        let tab = self.list.remove(index);
        if self.active > index || self.active >= self.list.len() {
            self.active = self.active.saturating_sub(1);
        }
        Some(tab)
    }

    pub fn select(&mut self, index: usize) {
        if index < self.list.len() {
            self.active = index;
        }
    }

    pub fn step(&mut self, by: isize) {
        let n = self.list.len() as isize;
        if n > 0 {
            self.active = (self.active as isize + by).rem_euclid(n) as usize;
        }
    }

    /// Move a tab; pinned tabs stay together at the start.
    pub fn move_tab(&mut self, from: usize, by: isize) {
        if from >= self.list.len() {
            return;
        }
        let pinned = self.pinned() as isize;
        let (lo, hi) = if self.list[from].pinned {
            (0, pinned - 1)
        } else {
            (pinned, self.list.len() as isize - 1)
        };
        let to = (from as isize + by).clamp(lo, hi) as usize;
        let shown = self.current().map(|t| t.id);
        let tab = self.list.remove(from);
        self.list.insert(to, tab);
        if let Some(i) = shown.and_then(|id| self.index_of(id)) {
            self.active = i;
        }
    }

    pub fn toggle_pin(&mut self, index: usize) {
        if index >= self.list.len() {
            return;
        }
        let shown = self.current().map(|t| t.id);
        let mut tab = self.list.remove(index);
        tab.pinned = !tab.pinned;
        let at = self.pinned();
        self.list.insert(at, tab);
        if let Some(i) = shown.and_then(|id| self.index_of(id)) {
            self.active = i;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tabs(n: u64) -> Tabs {
        let mut t = Tabs::default();
        for i in 1..=n {
            t.add(Tab::new(i, i * 10), false);
        }
        t
    }
    fn ids(t: &Tabs) -> Vec<u64> {
        t.list.iter().map(|t| t.id).collect()
    }

    #[test]
    fn add_remove_move_and_pin() {
        let mut t = tabs(3);
        assert_eq!(t.active, 2);
        t.select(0);
        t.add(Tab::new(4, 40), true);
        assert_eq!(ids(&t), [1, 4, 2, 3]);
        t.move_tab(1, 1);
        assert_eq!(ids(&t), [1, 2, 4, 3]);
        assert_eq!(t.current().unwrap().id, 4);
        t.toggle_pin(3);
        assert_eq!(ids(&t), [3, 1, 2, 4]);
        assert_eq!(t.current().unwrap().id, 4);
        t.move_tab(1, -5);
        assert_eq!(ids(&t), [3, 1, 2, 4], "cannot pass a pinned tab");
        t.remove(0);
        assert_eq!(t.current().unwrap().id, 4);
        t.step(1);
        assert_eq!(t.current().unwrap().id, 1);
    }

    #[test]
    fn splits_close_back_into_one() {
        let mut tab = Tab::new(1, 10);
        tab.split(11, true);
        tab.split(12, false);
        assert_eq!(tab.root.leaves(), [10, 11, 12]);
        assert_eq!(tab.focus, 12);
        tab.next_pane();
        assert_eq!(tab.focus, 10);
        assert!(tab.close_pane(10));
        assert_eq!(tab.focus, 11);
        assert!(tab.close_pane(11));
        assert!(!tab.close_pane(12));
    }
}
