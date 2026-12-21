use super::*;
use std::fs;
use tempfile::{tempdir, TempDir};

fn notebook() -> (TempDir, Notes) {
    let root = tempdir().unwrap();
    let library = Library::load(root.path().to_owned()).unwrap();
    (
        root,
        Notes {
            library,
            ..Default::default()
        },
    )
}
fn key(n: &mut Notes, code: KeyCode, mods: KeyModifiers) {
    n.handle(Scheme::Vim, KeyEvent::new(code, mods)).unwrap();
}
fn press(n: &mut Notes, c: char) {
    key(n, KeyCode::Char(c), KeyModifiers::NONE);
}
fn enter(n: &mut Notes) {
    key(n, KeyCode::Enter, KeyModifiers::NONE);
}
fn save(n: &mut Notes) {
    key(n, KeyCode::Char('s'), KeyModifiers::CONTROL);
}
fn page(n: &mut Notes, kind: char, name: &str, body: &str) {
    press(n, kind);
    assert!(n.paste(name));
    enter(n);
    assert!(n.paste(body));
    save(n);
}

#[test]
fn folds_search_moves_and_order_survive_a_roundtrip() {
    let (root, mut n) = notebook();
    page(&mut n, 'n', "Root one", "first");
    page(&mut n, 'c', "Child", "Марс");
    page(&mut n, 'c', "Grandchild", "last");
    for c in "hhhh".chars() {
        press(&mut n, c);
    }
    assert_eq!(n.tree.len(), 1);
    press(&mut n, '/');
    n.paste("марс");
    enter(&mut n);
    assert_eq!(n.selected, 1);
    press(&mut n, 'm');
    let rows = &n.picker.as_ref().unwrap().rows;
    assert_eq!(
        rows.len(),
        2,
        "neither self nor descendants can be a parent"
    );
    enter(&mut n);
    key(&mut n, KeyCode::Up, KeyModifiers::ALT);
    let library = Library::load(root.path().to_owned()).unwrap();
    assert_eq!(library.path(2), "Child  /  Grandchild");
    assert_eq!(library.bodies, ["Марс", "first", "last"]);
    assert_eq!(n.tree[0].0, n.selected);
}

#[test]
fn searchable_icons_and_stable_links() {
    let (root, mut n) = notebook();
    page(&mut n, 'n', "A", "start");
    page(&mut n, 'n', "B", "end");
    press(&mut n, 'i');
    assert!(n.picker.as_ref().unwrap().rows.len() > 6000);
    n.paste("brain");
    enter(&mut n);
    enter(&mut n);
    key(&mut n, KeyCode::Char('p'), KeyModifiers::CONTROL);
    enter(&mut n);
    save(&mut n);
    press(&mut n, 'b');
    enter(&mut n);
    assert_eq!(n.selected, 0);
    press(&mut n, 'r');
    n.paste(" renamed");
    enter(&mut n);
    press(&mut n, 'b');
    enter(&mut n);
    assert_eq!(n.selected, 1);
    let library = Library::load(root.path().to_owned()).unwrap();
    assert_ne!(library.pages[0].icon, library.pages[1].icon);
    assert_eq!(
        library.bodies[1],
        format!("end[A]({}.md)", library.pages[0].id)
    );
}

#[test]
fn archiving_a_leaf_is_reversible() {
    let (_root, mut n) = notebook();
    page(&mut n, 'n', "A", "private");
    press(&mut n, 'D');
    press(&mut n, 'y');
    assert!(n.tree.is_empty());
    press(&mut n, 'R');
    enter(&mut n);
    assert_eq!(n.tree.len(), 1);
    assert_eq!(n.library.bodies[n.selected], "private");
}

#[test]
fn conflict_preserves_both_versions_and_the_editor() {
    let (root, mut n) = notebook();
    page(&mut n, 'n', "Page", "base");
    let path = root.path().join(format!("{}.md", n.library.pages[0].id));
    enter(&mut n);
    n.paste(" + mine");
    fs::write(&path, "theirs").unwrap();
    assert!(n
        .handle(
            Scheme::Ide,
            KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL)
        )
        .is_err());
    assert_eq!(fs::read_to_string(path).unwrap(), "theirs");
    assert_eq!(n.external_text(), Some("base + mine"));
    assert!(fs::read_dir(root.path())
        .unwrap()
        .flatten()
        .any(|entry| entry.file_name().to_string_lossy().ends_with(".draft.md")));
}

#[test]
fn malformed_outline_and_stale_writer_are_rejected() {
    let (root, mut n) = notebook();
    page(&mut n, 'n', "A", "text");
    let mut stale = Library::load(root.path().to_owned()).unwrap();
    page(&mut n, 'c', "B", "text");
    assert!(stale.update(1, Page::new("new".into(), None)).is_err());
    let mut cycle = n.library.pages.clone();
    cycle[0].parent = Some(cycle[1].id.clone());
    crate::persist::save_json(&root.path().join("tree.json"), &cycle).unwrap();
    assert!(Library::load(root.path().to_owned()).is_err());
}

#[test]
fn typing_vim_and_paste_do_not_invoke_tree_actions() {
    let (_root, mut n) = notebook();
    press(&mut n, 'n');
    n.paste("Note");
    enter(&mut n);
    n.paste("- [x] q,\r\n- [x] two");
    enter(&mut n);
    press(&mut n, '三');
    key(&mut n, KeyCode::Esc, KeyModifiers::NONE);
    for c in "ggyyGpddub".chars() {
        press(&mut n, c);
    }
    assert_eq!(
        n.external_text(),
        Some("- [x] q,\n- [x] two\n- [ ] 三\n- [x] q,")
    );
    key(&mut n, KeyCode::Esc, KeyModifiers::NONE);
    assert!(!n.modal());
}

#[test]
fn editing_uses_one_page_and_keeps_the_sidebar_when_it_fits() {
    use ratatui::{backend::TestBackend, Terminal};
    let (_root, mut n) = notebook();
    page(&mut n, 'n', "Coffee", "# Roasting\n- [ ] Buy beans");
    let mut app = App::new();
    app.notes = n;
    app.current_tab = crate::app::Tab::Notes;
    app.notes_key(KeyEvent::from(KeyCode::Enter));
    for (w, h) in [(40, 12), (120, 25), (160, 25)] {
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        term.draw(|f| crate::ui::render(f, &mut app)).unwrap();
        let screen = term
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect::<String>();
        assert!(screen.contains("Coffee"));
        assert!(screen.contains("# Roasting"));
        assert_eq!(screen.matches("Roasting").count(), 1);
        assert_eq!(
            screen.matches("Coffee").count(),
            if w >= 120 { 2 } else { 1 }
        );
        assert_eq!(app.notes.tree_area.is_empty(), w < 120);
        if w >= 120 {
            let area = app.notes.tree_area;
            let cell = &term.backend().buffer()[(area.x, area.y)];
            assert_eq!(cell.bg, crate::ui::palette::unfocused_row_bg());
        }
    }
}

#[test]
fn page_focus_follows_tasks_and_f1_saves_from_insert_mode() {
    for scheme in [Scheme::Ide, Scheme::Vim] {
        let (_root, mut n) = notebook();
        page(&mut n, 'n', "A", "before");
        n.handle(scheme, KeyEvent::from(KeyCode::Char('f')))
            .unwrap();
        assert!(n.paste(" after"));
        n.handle(scheme, KeyEvent::from(KeyCode::F(1))).unwrap();
        assert!(!n.modal());
        assert_eq!(n.library.bodies[0], "before after");
    }
}

#[test]
fn clicking_the_list_saves_before_selecting_the_next_page() {
    use ratatui::{backend::TestBackend, Terminal};
    let (_root, mut n) = notebook();
    page(&mut n, 'n', "A", "first");
    page(&mut n, 'n', "B", "second");
    let mut app = App::new();
    app.notes = n;
    app.current_tab = crate::app::Tab::Notes;
    let mut term = Terminal::new(TestBackend::new(120, 30)).unwrap();
    term.draw(|f| crate::ui::render(f, &mut app)).unwrap();
    let tree = app.notes.tree_area;
    let body = app.notes.body_area;
    assert_eq!(
        term.backend().buffer()[(tree.x, tree.y + 1)].bg,
        crate::ui::palette::selected_row_bg()
    );
    let click = |area: Rect| MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: area.x + 4,
        row: area.y,
        modifiers: KeyModifiers::NONE,
    };
    app.mouse(click(body));
    assert!(app.paste_into_input("!"));
    app.mouse(click(tree));
    assert_eq!(app.notes.selected, 0);
    assert_eq!(app.notes.library.bodies[1], "second!");
    assert!(!app.notes.modal());
}

#[test]
fn wiki_links_anchor_history_and_tag_browsing() {
    let (_root, mut n) = notebook();
    page(&mut n, 'n', "Page B", "# Intro\n\n## Target here\n\n#rust");
    page(&mut n, 'n', "A", "Read [[Page B#Target here|this]].");
    press(&mut n, 'b');
    enter(&mut n);
    assert_eq!(n.selected, 0);
    assert_eq!(n.reader.target, Some(9));
    key(&mut n, KeyCode::Left, KeyModifiers::ALT);
    assert_eq!(n.selected, 1);
    key(&mut n, KeyCode::Right, KeyModifiers::ALT);
    assert_eq!(n.selected, 0);
    press(&mut n, 'b');
    enter(&mut n);
    assert_eq!(n.selected, 1);
    press(&mut n, 't');
    n.paste("rust");
    enter(&mut n);
    assert_eq!(n.selected, 0);
    press(&mut n, 'o');
    n.paste("target");
    enter(&mut n);
    assert_eq!(n.reader.target, Some(9));
}

#[test]
fn section_folds_and_checklist_edits_do_not_rewrite_other_markdown() {
    use ratatui::{backend::TestBackend, Terminal};
    let (root, mut n) = notebook();
    let body = "# Plan\n\n- [ ] tea\n- [x] bread\n\n## Sub\n\nMore\n\n# Later\n\n`[ ]`";
    page(&mut n, 'n', "List", body);
    let mut app = App::new();
    app.current_tab = crate::app::Tab::Notes;
    app.notes = n;
    let mut term = Terminal::new(TestBackend::new(120, 28)).unwrap();
    press(&mut app.notes, 'z');
    enter(&mut app.notes);
    term.draw(|f| crate::ui::render(f, &mut app)).unwrap();
    let shown = app
        .notes
        .reader
        .rows
        .iter()
        .map(ToString::to_string)
        .collect::<String>();
    assert!(
        shown.contains("Plan")
            && shown.contains("Later")
            && !shown.contains("tea")
            && !shown.contains("More"),
        "{shown}"
    );
    press(&mut app.notes, ' ');
    enter(&mut app.notes);
    assert_eq!(
        Library::load(root.path().to_owned()).unwrap().bodies[0],
        body.replacen("[ ]", "[x]", 1)
    );
    term.draw(|f| crate::ui::render(f, &mut app)).unwrap();
    let (row, col, _) = app.notes.reader.boxes[0];
    let area = app.notes.body_area;
    app.mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: area.x + col as u16,
        row: area.y + row as u16,
        modifiers: KeyModifiers::NONE,
    });
    assert!(!app.notes.modal());
    assert_eq!(app.notes.library.bodies[0], body);
}

#[test]
fn live_edit_keeps_the_active_block_raw_and_never_changes_source() {
    use ratatui::{backend::TestBackend, Terminal};
    let (_root, mut n) = notebook();
    let body = "# Header\n\n**one**\n\n*two*";
    page(&mut n, 'n', "Live", body);
    enter(&mut n);
    key(&mut n, KeyCode::Char('g'), KeyModifiers::CONTROL);
    let mut app = App::new();
    app.current_tab = crate::app::Tab::Notes;
    app.notes = n;
    let mut term = Terminal::new(TestBackend::new(120, 28)).unwrap();
    let mut draw = |app: &mut App| {
        term.draw(|f| crate::ui::render(f, app)).unwrap();
        term.backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect::<String>()
    };
    let screen = draw(&mut app);
    assert!(
        screen.contains("*two*") && !screen.contains("**one**") && !screen.contains("# Header")
    );
    key(&mut app.notes, KeyCode::Up, KeyModifiers::NONE);
    key(&mut app.notes, KeyCode::Up, KeyModifiers::NONE);
    let screen = draw(&mut app);
    assert!(screen.contains("**one**") && !screen.contains("*two*"));
    save(&mut app.notes);
    assert_eq!(app.notes.library.bodies[0], body);
}

#[test]
fn only_explicit_web_link_selection_opens_a_browser() {
    let (_root, mut n) = notebook();
    page(
        &mut n,
        'n',
        "Links",
        "See https://example.org/doc, [local](file:///tmp/test) or `https://hidden.com`.",
    );
    press(&mut n, 'b');
    assert_eq!(n.picker.as_ref().unwrap().rows.len(), 2);
    assert!(n.reader.external.is_none());
    enter(&mut n);
    assert_eq!(
        n.reader.external.take().as_deref(),
        Some("https://example.org/doc")
    );
    press(&mut n, 'b');
    key(&mut n, KeyCode::Down, KeyModifiers::NONE);
    assert!(n
        .handle(Scheme::Vim, KeyEvent::from(KeyCode::Enter))
        .is_err());
    assert!(n.reader.external.is_none());
}

#[test]
fn x_then_y_trashes_a_folded_branch_and_one_restore_brings_it_all_back() {
    let (root, mut n) = notebook();
    page(&mut n, 'n', "Folder", "a");
    page(&mut n, 'c', "Child", "b");
    page(&mut n, 'c', "Grandchild", "c");
    page(&mut n, 'n', "Other", "d");
    let before = n.library.pages.clone();
    n.select(0);
    press(&mut n, 'h');
    assert_eq!(n.tree.len(), 2);
    for cancel in ['n', 'q'] {
        press(&mut n, 'x');
        assert!(n.confirming());
        enter(&mut n);
        assert!(n.confirming());
        press(&mut n, cancel);
        assert!(!n.modal());
        assert_eq!(n.library.pages, before);
    }
    press(&mut n, 'x');
    press(&mut n, 'y');
    assert_eq!(n.tree, [(3, 0, false)]);
    assert_eq!(n.selected, 3);
    n.library = Library::load(root.path().to_owned()).unwrap();
    press(&mut n, 'u');
    let p = n.picker.as_ref().unwrap();
    assert_eq!(p.rows.len(), 1);
    assert!(p.rows[0].1.contains("30d left"));
    n.paste("grandchild");
    enter(&mut n);
    assert_eq!(n.library.pages, before);
    assert_eq!(n.library.bodies, ["a", "b", "c", "d"]);
    assert_eq!(
        n.tree,
        [(0, 0, true), (1, 1, true), (2, 2, false), (3, 0, false)]
    );
}

#[test]
fn trash_expiry_removes_only_the_expired_branch_and_its_markdown() {
    let (root, mut n) = notebook();
    page(&mut n, 'n', "Folder", "a");
    page(&mut n, 'c', "Child", "b");
    page(&mut n, 'n', "Other", "c");
    let paths: Vec<_> = n
        .library
        .pages
        .iter()
        .map(|p| root.path().join(format!("{}.md", p.id)))
        .collect();
    let now = 1_750_000_000;
    n.library.trash(0, now).unwrap();
    let end = now + 30 * 86400;
    let load = |time| Library::load_at(root.path().to_owned(), time).unwrap();
    assert_eq!(load(end - 1).pages.len(), 3);
    assert!(paths.iter().all(|p| p.is_file()));
    let clean = load(end);
    assert_eq!(clean.bodies, ["c"]);
    assert!(!paths[0].exists() && !paths[1].exists() && paths[2].exists());
    assert_eq!(load(end + 1).pages.len(), 1);
    assert!(
        n.library.restore(0).is_err(),
        "a stale instance must not resurrect purged entries"
    );
}

#[test]
fn deleting_the_parent_later_does_not_merge_independent_deletions() {
    let (root, mut n) = notebook();
    page(&mut n, 'n', "Parent", "a");
    page(&mut n, 'c', "Child", "b");
    let now = 1_750_000_000;
    n.library.trash(1, now).unwrap();
    n.library.trash(0, now + 3600).unwrap();
    n.library.restore(0).unwrap();
    assert!(n.library.pages[1].archived);
    let clean = Library::load_at(root.path().to_owned(), now + 30 * 86400).unwrap();
    assert_eq!(clean.bodies, ["a"]);
    assert!(!clean.pages[0].archived);
}

#[test]
fn legacy_archives_have_no_invented_expiry_date() {
    let (root, mut n) = notebook();
    page(&mut n, 'n', "Old", "keep");
    let mut old = n.library.pages[0].clone();
    old.archived = true;
    n.library.update(0, old).unwrap();
    let mut lib = Library::load_at(root.path().to_owned(), i64::MAX).unwrap();
    assert_eq!(lib.trash_rows("", 100).len(), 1);
    lib.restore(0).unwrap();
    assert_eq!(lib.bodies, ["keep"]);
}

#[test]
fn a_concurrent_editor_cannot_overwrite_a_trashed_note() {
    let (root, mut n) = notebook();
    page(&mut n, 'n', "A", "original");
    let mut editor = Library::load(root.path().to_owned()).unwrap();
    press(&mut n, 'x');
    press(&mut n, 'y');
    assert!(editor.write(0, "new draft").is_err());
    assert_eq!(
        Library::load(root.path().to_owned()).unwrap().bodies,
        ["original"]
    );
    assert!(fs::read_dir(root.path()).unwrap().flatten().any(|f| f
        .file_name()
        .to_string_lossy()
        .ends_with(".draft.md")
        && fs::read_to_string(f.path()).unwrap() == "new draft"));
}

// `n`, `c` and `r` type the title into the outline row, cursor last. A new
// page takes the row it will keep, and joins the notebook only on Enter.
#[test]
fn a_title_is_typed_into_the_outline() {
    use ratatui::{backend::TestBackend, Terminal};
    fn outline(app: &mut App) -> Vec<String> {
        let mut term = Terminal::new(TestBackend::new(120, 12)).unwrap();
        term.draw(|f| crate::ui::render(f, app)).unwrap();
        let area = app.notes.tree_area;
        let buf = term.backend().buffer();
        (area.top()..area.bottom())
            .map(|y| {
                let row: String = (area.left()..area.right())
                    .map(|x| buf[(x, y)].symbol())
                    .collect();
                row.trim_end().to_string()
            })
            .filter(|row| !row.is_empty())
            .collect()
    }
    let (_root, n) = notebook();
    let mut app = App::new();
    app.notes = n;
    app.current_tab = crate::app::Tab::Notes;

    press(&mut app.notes, 'n');
    assert_eq!(outline(&mut app), ["   󱇗 ▎"]);
    app.notes.paste("TPS");
    assert_eq!(outline(&mut app), ["   󱇗 TPS▎"]);
    enter(&mut app.notes);
    save(&mut app.notes);
    page(&mut app.notes, 'c', "Netcode", "");
    page(&mut app.notes, 'n', "Home", "");

    key(&mut app.notes, KeyCode::Up, KeyModifiers::NONE);
    key(&mut app.notes, KeyCode::Up, KeyModifiers::NONE);
    press(&mut app.notes, 'c');
    app.notes.paste("AI");
    let rows = [" ▾ 󱇗 TPS", "     󱇗 Netcode", "     󱇗 AI▎", "   󱇗 Home"];
    assert_eq!(outline(&mut app), rows);
    key(&mut app.notes, KeyCode::Esc, KeyModifiers::NONE);
    assert_eq!(app.notes.library.pages.len(), 3);
    assert_eq!(outline(&mut app).len(), 3);

    press(&mut app.notes, 'r');
    app.notes.paste(" 2");
    assert_eq!(outline(&mut app)[0], " ▾ 󱇗 TPS 2▎");
    enter(&mut app.notes);
    assert_eq!(outline(&mut app)[0], " ▾ 󱇗 TPS 2");
}

#[cfg(unix)]
#[test]
fn a_card_links_by_hash_shows_its_name_and_opens_on_the_board() {
    use ratatui::{backend::TestBackend, Terminal};
    crate::test_util::with_temp_home(|| {
        let mut app = App::new();
        app.tasks.reload();
        let add = |app: &mut App, name: &str| app.tasks.board.add(name).unwrap().unwrap();
        add(&mut app, "Buy tea");
        let id = add(&mut app, "Fix the bots");
        app.keys = Scheme::Vim;
        app.set_tab(crate::app::Tab::Notes);
        let press = |app: &mut App, code| app.notes_key(KeyEvent::from(code));
        let typed = |app: &mut App, text: &str| {
            for c in text.chars() {
                app.notes_key(KeyEvent::from(KeyCode::Char(c)));
            }
        };
        let screen = |app: &mut App| {
            let mut term = Terminal::new(TestBackend::new(120, 28)).unwrap();
            term.draw(|f| crate::ui::render(f, app)).unwrap();
            crate::ui::common::buffer_to_string(term.backend().buffer())
        };
        typed(&mut app, "nPlan");
        press(&mut app, KeyCode::Enter);

        // Headings and tags stay text: only Tab takes a card.
        typed(&mut app, "# Bots #bots");
        assert!(screen(&mut app).contains("Link a task"));
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Enter);
        typed(&mut app, "See #fixbo");
        press(&mut app, KeyCode::Tab);
        typed(&mut app, ".");
        app.notes_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
        assert_eq!(
            app.notes.library.bodies[0],
            format!("# Bots #bots\n\nSee [Fix the bots](#{id}).")
        );
        let shown = screen(&mut app);
        assert!(
            shown.contains("Fix the bots.") && !shown.contains(&id),
            "{shown}"
        );

        // The board's name wins; a machine without the card has the written one.
        let mut renamed = app.tasks.board.get(&id).unwrap().clone();
        renamed.title = Some("Mend the bots".into());
        app.notes.cards = Cards::of(&[renamed]);
        app.notes.reader.rows.clear();
        assert!(screen(&mut app).contains("Mend the bots."));
        app.notes.cards = Cards::default();
        app.notes.reader.rows.clear();
        let shown = screen(&mut app);
        assert!(
            shown.contains("Fix the bots.") && !shown.contains(&id),
            "{shown}"
        );
        app.notes.prompt(Prompt::Links);
        let rows = &app.notes.picker.as_ref().unwrap().rows;
        assert!(rows[0].1.ends_with("Fix the bots  ·  not on this board"));
        app.notes.picker = None;

        app.tasks.filter = "tea".into();
        press(&mut app, KeyCode::Char('b'));
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.current_tab, crate::app::Tab::Tasks);
        assert_eq!(app.selected_board_task().unwrap().task_id, id);
    });
}
