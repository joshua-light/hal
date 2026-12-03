use super::Effect;
use crate::app::App;
use crate::inbox::Act;

/// Inbox-tab commands ([`crate::inbox`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InboxCommand {
    NavUp,
    NavDown,
    /// The selected item where it lives: its thread in the browser.
    Open,
    /// `1`–`9`: pick that option of the selected item.
    Pick(u8),
    /// Close the selected item where it lives.
    Resolve,
    /// Mark the selected item seen: it leaves the list until it moves on.
    Seen,
    /// Hide every item of the selected item's group, each until it moves on.
    HideGroup,
    /// Show the selected item told in plain words by its source, or its
    /// page again.
    Explain,
    /// Ask every source now instead of at the next poll.
    Refresh,
    /// Scroll the page beside the list toward its start, or back to its end.
    PageUp,
    PageDown,
}

/// Lines a page key scrolls.
const PAGE: i32 = 10;

impl App {
    pub(super) fn execute_inbox(&mut self, cmd: InboxCommand) -> Vec<Effect> {
        use InboxCommand::*;
        match cmd {
            NavUp => self.inbox.nav(-1),
            NavDown => self.inbox.nav(1),
            PageUp => self.inbox.page_scroll += PAGE,
            PageDown => self.inbox.page_scroll -= PAGE,
            Open => return self.inbox_open(),
            Pick(n) => return self.inbox_pick(n),
            Resolve => return self.inbox_resolve(),
            Explain => return self.inbox_explain(),
            Seen => {
                if self.inbox.hide_selected() {
                    let n = self.inbox.hidden.len();
                    self.set_status(format!("seen — back when it moves on · {n} seen"));
                }
            }
            HideGroup => {
                if let Some(group) = self.inbox.hide_selected_group() {
                    self.set_status(format!("{group}: hidden until each item moves on"));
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
        let effect = Effect::InboxAct {
            source: picked.source.to_string(),
            key: picked.item.key.clone(),
            act: Act::Pick(n),
        };
        self.set_status(format!("picking {n}…"));
        vec![effect]
    }

    fn inbox_explain(&mut self) -> Vec<Effect> {
        let Some(picked) = self.inbox.selected() else {
            return Vec::new();
        };
        if !picked.item.explainable {
            self.set_status("its source can't explain this item".into());
            return Vec::new();
        }
        let effect = Effect::InboxExplain {
            source: picked.source.to_string(),
            key: picked.item.key.clone(),
        };
        match self.inbox.toggle_explanation() {
            true => {
                self.set_status("explaining…".into());
                vec![effect]
            }
            false => Vec::new(),
        }
    }

    fn inbox_resolve(&mut self) -> Vec<Effect> {
        let Some(picked) = self.inbox.selected() else {
            return Vec::new();
        };
        if !picked.item.resolvable {
            self.set_status("its source can't resolve this item — space marks it seen".into());
            return Vec::new();
        }
        let effect = Effect::InboxAct {
            source: picked.source.to_string(),
            key: picked.item.key.clone(),
            act: Act::Resolve,
        };
        self.set_status("resolving…".into());
        vec![effect]
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::app::command::Command;
    use crate::app::test_support::{app_with, status};
    use crate::app::Explanation;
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
                vec![Effect::InboxAct {
                    source: "bb".into(),
                    key: "t@1".into(),
                    act: Act::Pick(2)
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

    #[test]
    fn resolve_asks_the_source_only_for_an_item_it_can_resolve() {
        crate::test_util::with_temp_home(|| {
            let (mut app, _rt) = app_with(vec![]);
            let done = Item {
                resolvable: true,
                ..question("done@1", 0)
            };
            with_items(&mut app, vec![question("t@1", 0), done]);
            assert!(inbox(&mut app, InboxCommand::Resolve).is_empty());
            assert_eq!(
                status(&app),
                "its source can't resolve this item — space marks it seen"
            );
            inbox(&mut app, InboxCommand::NavDown);
            assert_eq!(
                inbox(&mut app, InboxCommand::Resolve),
                vec![Effect::InboxAct {
                    source: "bb".into(),
                    key: "done@1".into(),
                    act: Act::Resolve
                }]
            );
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

    // `e` asks the source once; again it shows the item, and again the
    // explanation it already has. A failed one is asked for anew.
    #[test]
    fn explain_toggles_and_asks_the_source_once() {
        crate::test_util::with_temp_home(|| {
            let (mut app, _rt) = app_with(vec![]);
            let explainable = Item {
                explainable: true,
                ..question("t@1", 0)
            };
            with_items(&mut app, vec![explainable]);
            let ask = vec![Effect::InboxExplain {
                source: "bb".into(),
                key: "t@1".into(),
            }];
            assert_eq!(inbox(&mut app, InboxCommand::Explain), ask);
            assert_eq!(app.inbox.explanation("t@1"), Some(&Explanation::Asked));
            app.inbox
                .adopt_explanation("t@1".into(), Ok("It fixes a thing.".into()));
            assert!(inbox(&mut app, InboxCommand::Explain).is_empty());
            assert_eq!(app.inbox.explanation("t@1"), None);
            assert!(inbox(&mut app, InboxCommand::Explain).is_empty());
            assert_eq!(
                app.inbox.explanation("t@1"),
                Some(&Explanation::Said("It fixes a thing.".into()))
            );
            app.inbox
                .adopt_explanation("t@1".into(), Err("bb: down".into()));
            inbox(&mut app, InboxCommand::Explain);
            assert_eq!(inbox(&mut app, InboxCommand::Explain), ask);
        });
    }

    #[test]
    fn an_item_its_source_cannot_explain_asks_nothing() {
        crate::test_util::with_temp_home(|| {
            let (mut app, _rt) = app_with(vec![]);
            with_items(&mut app, vec![question("t@1", 0)]);
            assert!(inbox(&mut app, InboxCommand::Explain).is_empty());
            assert_eq!(status(&app), "its source can't explain this item");
        });
    }
}
