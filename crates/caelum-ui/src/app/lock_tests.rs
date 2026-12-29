// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The app's password, from setting it to what too many wrong ones do.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use caelum_core::{LockPassword, Protocol, Storage};
use gpui::{AppContext as _, Entity, TestAppContext, VisualTestContext};

use super::CaelumApp;
use crate::settings::SettingsPanel;
use crate::state::ChatState;
use crate::{PlatformHooks, Protection};

struct Locked {
    cx: VisualTestContext,
    app: Entity<CaelumApp>,
    chat: Entity<ChatState>,
    storage: Storage,
    erased: Rc<Cell<bool>>,
    protected: Rc<RefCell<Vec<Protection>>>,
    dir: tempfile::TempDir,
}

impl Locked {
    /// The app with an account and, if any, this password, in a window that
    /// has focus.
    fn new(password: Option<&str>, erase_after: Option<u32>, cx: &mut TestAppContext) -> Self {
        cx.update(|cx| {
            gpui_base::init(cx);
            super::bind_keys(cx);
        });
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(dir.path(), false).unwrap();
        let mut lock = caelum_core::AppLock::load(dir.path());
        if let Some(password) = password {
            lock.set_password(Some(LockPassword::new(password).unwrap()))
                .unwrap();
            lock.set_erase_after(erase_after).unwrap();
        }
        let chat = cx.new(|cx| ChatState::new(storage.clone(), cx));
        chat.update(cx, |chat, cx| {
            chat.add_demo_account(Protocol::Matrix, "@me:example.org", Vec::new(), cx);
        });
        let erased = Rc::new(Cell::new(false));
        let protected = Rc::new(RefCell::new(Vec::new()));
        let hooks = PlatformHooks {
            erased: Some(Rc::new({
                let erased = erased.clone();
                move |_| erased.set(true)
            })),
            protect: Some(Rc::new({
                let protected = protected.clone();
                move |protection, _| {
                    protected.borrow_mut().push(protection);
                    Ok(())
                }
            })),
            ..Default::default()
        };
        let mut view = None;
        let window = cx.add_window(|window, cx| {
            let app = cx.new(|cx| CaelumApp::new(chat.clone(), hooks, window, cx));
            view = Some(app.clone());
            gpui_base::Root::new(app, window, cx)
        });
        let mut locked = Self {
            cx: VisualTestContext::from_window(window.into(), cx),
            app: view.unwrap(),
            chat,
            storage,
            erased,
            protected,
            dir,
        };
        locked.focus();
        locked
    }

    fn draw(&mut self) {
        for _ in 0..2 {
            self.cx.run_until_parked();
            self.cx.update(|window, cx| {
                let _ = window.draw(cx);
            });
        }
        self.cx.run_until_parked();
    }

    fn focus(&mut self) {
        self.cx.update(|window, _| window.activate_window());
        self.draw();
    }

    fn leave(&mut self) {
        self.cx.deactivate_window();
        self.draw();
    }

    fn is_locked(&self) -> bool {
        self.chat.read_with(&self.cx, |chat, _| chat.is_locked())
    }

    fn give(&mut self, password: &str) {
        let screen = self
            .app
            .read_with(&self.cx, |app, _| app.lock.screen.clone());
        screen.update_in(&mut self.cx, |screen, window, cx| {
            screen.give(password, window, cx)
        });
        self.draw();
    }

    fn settings(&mut self) -> Entity<SettingsPanel> {
        let account = self
            .chat
            .read_with(&self.cx, |chat, _| chat.active_account.clone().unwrap());
        let settings = self.app.read_with(&self.cx, |app, _| app.settings.clone());
        settings.update_in(&mut self.cx, |panel, window, cx| {
            panel.open(&account, window, cx);
            panel.demo_page("App lock", cx);
        });
        self.draw();
        settings
    }
}

#[gpui::test]
fn the_app_locks_whenever_the_user_leaves_it(cx: &mut TestAppContext) {
    let mut app = Locked::new(Some("4711"), None, cx);
    assert!(app.is_locked(), "it starts locked");
    app.give("4712");
    assert!(app.is_locked());
    app.give("4711");
    assert!(!app.is_locked());
    app.leave();
    assert!(app.is_locked());
    app.focus();
    assert!(app.is_locked(), "coming back is not enough");
    app.give("4711");
    assert!(!app.is_locked());
}

#[gpui::test]
fn without_a_password_nothing_locks(cx: &mut TestAppContext) {
    let mut app = Locked::new(None, None, cx);
    assert!(!app.is_locked());
    app.leave();
    assert!(!app.is_locked());
}

#[gpui::test]
fn keys_reach_only_the_password_while_locked(cx: &mut TestAppContext) {
    let mut app = Locked::new(Some("4711"), None, cx);
    // Finds a conversation, when unlocked.
    app.cx.simulate_keystrokes("ctrl-k");
    app.draw();
    assert!(!app.app.read_with(&app.cx, |app, _| app.switcher.shown));
    let back = app.app.read_with(&app.cx, |app, cx| app.back_target(cx));
    assert!(back.is_none());
    app.cx.simulate_input("4711");
    app.cx.simulate_keystrokes("enter");
    app.draw();
    assert!(!app.is_locked());
    app.cx.simulate_keystrokes("ctrl-k");
    app.draw();
    assert!(app.app.read_with(&app.cx, |app, _| app.switcher.shown));
}

#[gpui::test]
fn leaving_while_the_password_is_checked_keeps_it_locked(cx: &mut TestAppContext) {
    let mut app = Locked::new(Some("4711"), None, cx);
    let tried = app
        .chat
        .update(&mut app.cx, |chat, _| chat.try_password().unwrap());
    app.leave();
    app.chat
        .update(&mut app.cx, |chat, cx| chat.unlock(&tried, cx));
    assert!(app.is_locked());
}

#[gpui::test]
fn enough_wrong_passwords_erase_everything(cx: &mut TestAppContext) {
    let mut app = Locked::new(Some("4711"), Some(3), cx);
    let file = app.dir.path().join("drafts.json");
    std::fs::write(&file, "{}").unwrap();
    app.give("1");
    app.give("2");
    // The right one starts the count again.
    app.give("4711");
    app.leave();
    app.focus();
    app.give("1");
    app.give("2");
    assert!(!app.erased.get() && file.exists());
    app.give("3");
    assert!(app.erased.get() && app.is_locked());
    assert!(!file.exists());
    assert!(app.storage.load_accounts().is_empty());
    assert_eq!(std::fs::read_dir(app.dir.path()).unwrap().count(), 0);
    assert!(
        app.chat
            .read_with(&app.cx, |chat, _| chat.accounts.is_empty())
    );
}

#[gpui::test]
fn wrong_passwords_erase_nothing_unless_asked_to(cx: &mut TestAppContext) {
    let mut app = Locked::new(Some("4711"), None, cx);
    for _ in 0..12 {
        app.give("1");
    }
    assert!(!app.erased.get());
    app.give("4711");
    assert!(!app.is_locked());
}

#[gpui::test]
fn the_settings_set_change_and_end_the_password(cx: &mut TestAppContext) {
    let mut app = Locked::new(None, None, cx);
    let panel = app.settings();
    let mut set = |on: bool, fields: [&str; 3]| {
        panel.update_in(&mut app.cx, |panel, window, cx| {
            panel.try_app_password(on, fields, window, cx)
        });
        app.draw();
        let result = panel.read_with(&app.cx, |panel, _| panel.app_password_result());
        let lock = caelum_core::AppLock::load(app.dir.path());
        (result.unwrap().is_ok(), lock.password())
    };
    assert!(matches!(set(true, ["", "123", "123"]), (false, None)));
    assert!(matches!(set(true, ["", "1234", "4321"]), (false, None)));
    let (ok, password) = set(true, ["", "1234", "1234"]);
    assert!(ok && password.unwrap().is("1234"));
    let (ok, password) = set(true, ["wrong", "5678", "5678"]);
    assert!(!ok && password.unwrap().is("1234"));
    let (ok, password) = set(true, ["1234", "5678", "5678"]);
    assert!(ok && password.unwrap().is("5678"));
    assert!(matches!(set(false, ["1234", "", ""]), (false, Some(_))));

    let erase_after = |app: &mut Locked, tries: &str| {
        panel.update_in(&mut app.cx, |panel, window, cx| {
            panel.try_erasing(tries, window, cx)
        });
        app.draw();
        caelum_core::AppLock::load(app.dir.path()).erase_after()
    };
    assert_eq!(erase_after(&mut app, "5"), Some(5));
    for wrong in ["0", "101", "many", ""] {
        assert_eq!(erase_after(&mut app, wrong), Some(5));
    }

    app.leave();
    assert!(app.is_locked());
    app.focus();
    app.give("5678");
    assert!(!app.is_locked());
    panel.update_in(&mut app.cx, |panel, window, cx| {
        panel.try_app_password(false, ["5678", "", ""], window, cx)
    });
    app.draw();
    app.leave();
    assert!(!app.is_locked());
}

#[gpui::test]
fn the_platform_hides_the_window_as_chosen(cx: &mut TestAppContext) {
    let mut app = Locked::new(None, None, cx);
    assert!(app.protected.borrow().is_empty(), "nothing to hide");
    let change = |app: &mut Locked, allowed| {
        app.chat.update(&mut app.cx, |chat, cx| {
            chat.change_app_lock(|lock| lock.set_screenshots(allowed), cx)
                .unwrap()
        });
        app.draw();
        app.protected.borrow().last().copied().unwrap()
    };
    let hidden = Protection {
        screenshots: true,
        recents: true,
    };
    assert_eq!(change(&mut app, false), hidden);
    assert_eq!(app.protected.borrow().len(), 1);
    assert!(!change(&mut app, true).screenshots);

    // The list of recent apps shows nothing of an app that locks.
    let password = LockPassword::new("4711").unwrap();
    app.chat.update(&mut app.cx, |chat, cx| {
        chat.change_app_lock(|lock| lock.set_password(Some(password)), cx)
            .unwrap()
    });
    app.draw();
    let last = app.protected.borrow().last().copied().unwrap();
    assert!(last.recents && !last.screenshots);
}
