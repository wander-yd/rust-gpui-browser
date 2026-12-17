//! The tab strip model: which tabs exist, which is active, which are discarded.
//! Pure data, no UI and no engine calls, so it can be unit tested.

use crate::engine::TabId;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tab {
    pub id: TabId,
    pub title: String,
    pub url: String,
    pub loading: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    /// A discarded tab keeps its URL and title but has no page view in the engine.
    pub discarded: bool,
}

impl Tab {
    /// What the tab strip shows: the page title, or the URL until a title arrives.
    pub fn label(&self) -> &str {
        if self.title.is_empty() {
            &self.url
        } else {
            &self.title
        }
    }
}

#[derive(Default)]
pub struct TabStrip {
    tabs: Vec<Tab>,
    active: Option<TabId>,
    next_id: u64,
}

impl TabStrip {
    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }

    pub fn len(&self) -> usize {
        self.tabs.len()
    }

    pub fn active_id(&self) -> Option<TabId> {
        self.active
    }

    pub fn active(&self) -> Option<&Tab> {
        self.active.and_then(|id| self.get(id))
    }

    pub fn get(&self, id: TabId) -> Option<&Tab> {
        self.tabs.iter().find(|tab| tab.id == id)
    }

    pub fn get_mut(&mut self, id: TabId) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|tab| tab.id == id)
    }

    /// Adds a tab at the end and returns its id. It does not become active.
    pub fn open(&mut self, url: &str) -> TabId {
        let id = TabId(self.next_id);
        self.next_id += 1;
        self.tabs.push(Tab {
            id,
            title: String::new(),
            url: url.to_string(),
            loading: false,
            can_go_back: false,
            can_go_forward: false,
            discarded: false,
        });
        id
    }

    /// Makes `id` the active tab. Returns the previously active tab if it changed.
    pub fn activate(&mut self, id: TabId) -> Option<TabId> {
        if self.get(id).is_none() || self.active == Some(id) {
            return None;
        }
        self.active.replace(id)
    }

    /// Removes a tab. If it was active, the tab to its right (or else its left) becomes the
    /// one to activate next, which is returned; the caller activates it.
    pub fn close(&mut self, id: TabId) -> Option<TabId> {
        let index = self.tabs.iter().position(|tab| tab.id == id)?;
        self.tabs.remove(index);
        if self.active != Some(id) {
            return None;
        }
        self.active = None;
        let next = self.tabs.get(index).or_else(|| self.tabs.last());
        next.map(|tab| tab.id)
    }

    /// Ids of tabs that are not active and still hold a page view.
    pub fn background_live(&self) -> Vec<TabId> {
        self.tabs
            .iter()
            .filter(|tab| Some(tab.id) != self.active && !tab.discarded)
            .map(|tab| tab.id)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_does_not_steal_the_active_tab() {
        let mut strip = TabStrip::default();
        let first = strip.open("https://a.example");
        strip.activate(first);
        let second = strip.open("https://b.example");
        assert_eq!(strip.active_id(), Some(first));
        assert_eq!(strip.activate(second), Some(first));
        assert_eq!(strip.active_id(), Some(second));
    }

    #[test]
    fn closing_the_active_tab_picks_the_right_neighbour_then_the_left() {
        let mut strip = TabStrip::default();
        let a = strip.open("a");
        let b = strip.open("b");
        let c = strip.open("c");
        strip.activate(b);
        assert_eq!(strip.close(b), Some(c));
        strip.activate(c);
        assert_eq!(strip.close(c), Some(a));
        strip.activate(a);
        assert_eq!(strip.close(a), None);
        assert_eq!(strip.len(), 0);
    }

    #[test]
    fn closing_a_background_tab_keeps_the_active_one() {
        let mut strip = TabStrip::default();
        let a = strip.open("a");
        let b = strip.open("b");
        strip.activate(a);
        assert_eq!(strip.close(b), None);
        assert_eq!(strip.active_id(), Some(a));
    }

    #[test]
    fn background_live_skips_active_and_discarded_tabs() {
        let mut strip = TabStrip::default();
        let a = strip.open("a");
        let b = strip.open("b");
        let c = strip.open("c");
        strip.activate(a);
        strip.get_mut(c).unwrap().discarded = true;
        assert_eq!(strip.background_live(), vec![b]);
    }

    #[test]
    fn label_falls_back_to_the_url() {
        let mut strip = TabStrip::default();
        let a = strip.open("https://a.example");
        assert_eq!(strip.get(a).unwrap().label(), "https://a.example");
        strip.get_mut(a).unwrap().title = "A".into();
        assert_eq!(strip.get(a).unwrap().label(), "A");
    }
}
