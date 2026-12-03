use super::Effect;
use crate::app::App;

/// Inbox-tab commands ([`crate::inbox`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InboxCommand {
    NavUp,
    NavDown,
    /// The selected item where it lives: its thread in the browser.
    Open,
    /// `1`–`9`: pick that option of the selected item.
    Pick(u8),
    /// Hide the selected item until it moves on.
    Hide,
    /// Ask every source now instead of at the next poll.
    Refresh,
    /// Scroll the page beside the list toward its start, or back to its end.
    PageUp,
    PageDown,
}

/// Lines a page key scrolls.
const PAGE: u16 = 10;

impl App {
    pub(super) fn execute_inbox(&mut self, cmd: InboxCommand) -> Vec<Effect> {
        use InboxCommand::*;
        match cmd {
            NavUp => self.inbox.nav(-1),
            NavDown => self.inbox.nav(1),
            PageUp => self.inbox.page_scroll = self.inbox.page_scroll.saturating_add(PAGE),
            PageDown => self.inbox.page_scroll = self.inbox.page_scroll.saturating_sub(PAGE),
            Open => return self.inbox_open(),
            Pick(n) => return self.inbox_pick(n),
            Hide => {
                if self.inbox.hide_selected() {
                    let n = self.inbox.hidden.len();
                    self.set_status(format!("hidden until it moves on — {n} hidden"));
                }
            }
            Refresh => {
                self.set_status("asking every source…".into());
                return vec![Effect::RefreshInbox];
            }
        }
        Vec::new()
    }

    fn inbox_open(&mut self) -> Vec<Effect> {
        let Some(picked) = self.inbox.selected() else {
            return Vec::new();
        };
        match picked.item.url.clone().or_else(|| picked.group.url.clone()) {
            Some(target) => vec![Effect::OpenExternal { target }],
            None => {
                self.set_status("this item points at nothing to open".into());
                Vec::new()
            }
        }
    }

    fn inbox_pick(&mut self, n: u8) -> Vec<Effect> {
        let Some(picked) = self.inbox.selected() else {
            return Vec::new();
        };
        if !picked.item.offers(n) {
            let msg = match picked.item.picks {
                0 => "this item has no options to pick".to_string(),
                max => format!("pick 1–{max}"),
            };
            self.set_status(msg);
            return Vec::new();
        }
        let effect = Effect::InboxPick {
            source: picked.source.to_string(),
            key: picked.item.key.clone(),
            n,
        };
        self.set_status(format!("picking {n}…"));
        vec![effect]
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::app::command::Command;
    use crate::app::test_support::{app_with, status};
    use crate::inbox::{Group, Item, Listing};

    fn inbox(app: &mut App, cmd: InboxCommand) -> Vec<Effect> {
        app.execute(Command::Inbox(cmd))
    }

    fn with_items(app: &mut App, items: Vec<Item>) {
        let listing = Listing {
            groups: vec![Group {
                title: "repo#1".into(),
                url: Some("https://host/pr/1".into()),
                items,
                ..Default::default()
            }],
        };
        app.inbox.update("bb", Ok(listing), &["bb"]);
    }

    fn question(key: &str, picks: u8) -> Item {
        Item {
            key: key.into(),
            title: "Which number?".into(),
            picks,
            ..Default::default()
        }
    }

    #[test]
    fn a_number_picks_an_option_the_item_offers() {
        crate::test_util::with_temp_home(|| {
            let (mut app, _rt) = app_with(vec![]);
            with_items(&mut app, vec![question("t@1", 3)]);
            assert_eq!(
                inbox(&mut app, InboxCommand::Pick(2)),
                vec![Effect::InboxPick {
                    source: "bb".into(),
                    key: "t@1".into(),
                    n: 2
                }]
            );
            assert!(inbox(&mut app, InboxCommand::Pick(4)).is_empty());
            assert_eq!(status(&app), "pick 1–3");
        });
    }

    #[test]
    fn an_item_with_no_options_picks_nothing() {
        crate::test_util::with_temp_home(|| {
            let (mut app, _rt) = app_with(vec![]);
            with_items(&mut app, vec![question("t@1", 0)]);
            assert!(inbox(&mut app, InboxCommand::Pick(1)).is_empty());
            assert_eq!(status(&app), "this item has no options to pick");
        });
    }

    // An item without a link of its own opens its group's.
    #[test]
    fn open_falls_back_to_the_groups_link() {
        crate::test_util::with_temp_home(|| {
            let (mut app, _rt) = app_with(vec![]);
            with_items(&mut app, vec![question("t@1", 0)]);
            assert_eq!(
                inbox(&mut app, InboxCommand::Open),
                vec![Effect::OpenExternal {
                    target: "https://host/pr/1".into()
                }]
            );
        });
    }
}
