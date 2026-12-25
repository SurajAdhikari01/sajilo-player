//! The pages behind the Back and Forward buttons.

use super::Screen;

/// Pages remembered in each direction.
const KEPT: usize = 32;

#[derive(Default)]
pub struct History {
    back: Vec<Screen>,
    forward: Vec<Screen>,
}

impl History {
    /// The viewer moved on from `from` by opening another page.
    pub fn leave(&mut self, from: Screen) {
        self.back.push(from);
        if self.back.len() > KEPT {
            self.back.remove(0);
        }
        self.forward.clear();
    }

    /// The page to go back to from `now`. Pages that are gone (`there` says) and
    /// the page already shown are passed over.
    pub fn back(&mut self, now: &Screen, there: impl Fn(&Screen) -> bool) -> Option<Screen> {
        let to = take(&mut self.back, now, there)?;
        self.forward.push(now.clone());
        Some(to)
    }

    /// The page to go forward to again.
    pub fn forward(&mut self, now: &Screen, there: impl Fn(&Screen) -> bool) -> Option<Screen> {
        let to = take(&mut self.forward, now, there)?;
        self.back.push(now.clone());
        Some(to)
    }

    pub fn can_go_back(&self, now: &Screen, there: impl Fn(&Screen) -> bool) -> bool {
        self.back.iter().any(|s| s != now && there(s))
    }

    pub fn can_go_forward(&self, now: &Screen, there: impl Fn(&Screen) -> bool) -> bool {
        self.forward.iter().any(|s| s != now && there(s))
    }
}

fn take(from: &mut Vec<Screen>, now: &Screen, there: impl Fn(&Screen) -> bool) -> Option<Screen> {
    let at = from.iter().rposition(|s| s != now && there(s))?;
    let to = from.get(at).cloned();
    from.truncate(at);
    to
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn all(_: &Screen) -> bool {
        true
    }

    #[test]
    fn goes_back_and_forward_through_pages() {
        let mut history = History::default();
        assert!(!history.can_go_back(&Screen::Home, all));
        history.leave(Screen::Home);
        let title = Screen::Detail("a".to_owned());
        assert_eq!(history.back(&title, all), Some(Screen::Home));
        assert_eq!(history.forward(&Screen::Home, all), Some(title));
        // Opening another page drops what was ahead.
        assert_eq!(
            history.back(&Screen::Detail("a".to_owned()), all),
            Some(Screen::Home)
        );
        history.leave(Screen::Home);
        assert!(!history.can_go_forward(&Screen::Search, all));
    }

    #[test]
    fn passes_over_a_player_page_whose_video_ended() {
        let detail = Screen::Detail("a".to_owned());
        let mut history = History::default();
        history.leave(Screen::Home);
        history.leave(detail.clone());
        history.leave(Screen::Title("a".to_owned()));
        let there = |s: &Screen| !matches!(s, Screen::Title(_));
        // On the title's page already: that entry doesn't count either.
        assert_eq!(history.back(&detail, there), Some(Screen::Home));
    }

    #[test]
    fn remembers_a_limited_number_of_pages() {
        let mut history = History::default();
        for n in 0..100 {
            history.leave(Screen::Detail(n.to_string()));
        }
        assert_eq!(history.back.len(), KEPT);
        assert_eq!(
            history.back(&Screen::Home, all),
            Some(Screen::Detail("99".to_owned()))
        );
    }
}
