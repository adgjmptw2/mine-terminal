//! Workspaces at run time (mine's ui/workspaces.js): the saved ones come back (with no tabs: every start is on the
//! home screen), switching keeps the other workspaces' shells running, a folder is added with Windows' folder
//! picker, renamed, taken out of the list; the narrow or wide sidebar. Saved to workspaces.json 700 ms after a change
//! and when the window closes (not in test runs unless NOOK_SMOKE_WORKSPACES asks).

use std::time::Duration;

use super::*;
use crate::text_input::{InputEvent, TextInput};
use crate::workspace_model::{self as model, Saved, Space};
use gpui::ClipboardItem;

const SAVE_AFTER: Duration = Duration::from_millis(700);

/// What a question box with a text field does with its answer.
pub(super) enum Prompted {
    RenameWs(String),
    AddAccount(nook::accounts::Vendor),
}

/// Reading and writing workspaces.json: always, except in test runs that did not ask for it (mine's keep_workspaces).
pub(super) fn persist() -> bool {
    crate::smoke::name().is_none() || nook::paths::env("NOOK_SMOKE_WORKSPACES").is_some()
}

/// The saved workspaces (or one for the start folder on a first run), and whether a file was there that could not
/// be read (locked, damaged, a newer format): it is kept aside before anything is written over it.
pub(super) fn initial(start_dir: Option<&std::path::Path>) -> (Saved, bool) {
    let path = nook::workspaces::path();
    let saved = persist().then(|| nook::workspaces::load(&path)).flatten().and_then(|v| model::load(&v));
    let unreadable = persist() && saved.is_none() && path.is_file();
    (saved.unwrap_or_else(|| model::first_run(&start_dir.map_or_else(|| "C:\\".to_string(), |p| p.to_string_lossy().into_owned()))), unreadable)
}

/// Local time as yyyymmdd-hhmmss (a file name part).
fn chrono_stamp() -> String {
    let (y, mo, d) = crate::pipeline_model::today();
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.as_secs());
    format!("{y:04}{mo:02}{d:02}-{secs}")
}

impl Workspace {
    /// The global indices of the tabs of the workspace in front, in strip order.
    pub(super) fn ws_indices(&self) -> Vec<usize> {
        self.tabs.iter().enumerate().filter(|(_, t)| t.ws == self.active_ws).map(|(i, _)| i).collect()
    }

    pub(super) fn space(&self, id: &str) -> Option<&Space> {
        self.spaces.iter().find(|s| s.id == id)
    }

    /// The workspace in front.
    pub fn active_space(&self) -> Option<&Space> {
        self.space(&self.active_ws)
    }

    /// How many tabs the strip shows (the workspace in front's). For smokes.
    pub fn strip_tabs(&self) -> usize {
        self.ws_indices().len()
    }

    /// The workspaces, in order, and the id of the one in front. For smokes.
    pub fn spaces_state(&self) -> (Vec<Space>, String, bool) {
        (self.spaces.clone(), self.active_ws.clone(), self.sidebar_wide)
    }

    /// The folder new shells of a tab in workspace `ws` start in.
    pub(super) fn folder_for(&self, ws: &str) -> Option<PathBuf> {
        if let Some(dir) = &self.cwd_override {
            return Some(dir.clone());
        }
        self.space(ws).and_then(|s| nook::workspaces::usable_dir(&s.path)).or_else(|| self.start_dir.clone())
    }

    /// Brings workspace `id` to the front: the tab shown there last (or its first), else its home screen.
    pub fn switch_ws(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.space(id).is_none() {
            return;
        }
        // Only a real change is saved (clicking the workspace already in front writes nothing).
        let changed = self.active_ws != id;
        self.active_ws = id.to_string();
        let target = self.ws_tab.get(id).and_then(|&t| self.tab_index(t)).filter(|&i| self.tabs[i].ws == id).or_else(|| self.ws_indices().first().copied());
        self.activate(target, window, cx);
        if changed {
            self.save_soon(cx);
        }
    }

    /// The folder picker (NOOK_SMOKE_PICK in a test run): a new workspace there, or the one already there.
    pub fn add_ws(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A double click must not queue a second picker behind the first (mine).
        if self.picking {
            return;
        }
        if crate::smoke::name().is_some() {
            if let Some(p) = nook::paths::env("NOOK_SMOKE_PICK") {
                self.add_folder(&p.to_string_lossy(), window, cx);
            }
            return;
        }
        let Some(owner) = crate::hwnd_of(window).map(|h| h as isize) else { return };
        self.picking = true;
        let initial = self.active_space().map(|s| PathBuf::from(&s.path));
        let (tx, rx) = futures::channel::oneshot::channel();
        // Its own thread: the dialog runs a message loop of its own, which must not run inside gpui's event handling.
        std::thread::spawn(move || {
            let _ = tx.send(nook::dialog::pick_folder_on_own_thread(owner, initial.as_deref(), "작업 공간 폴더"));
        });
        cx.spawn_in(window, async move |ws: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| {
            let picked = rx.await.ok().flatten();
            let _ = cx.update(|window, app| {
                ws.update(app, |ws, cx| {
                    ws.picking = false;
                    match picked {
                        Some(p) => ws.add_folder(&p.to_string_lossy(), window, cx),
                        None => ws.focus_active(window, cx),
                    }
                })
            });
        })
        .detach();
    }

    pub fn add_folder(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let path = nook::workspaces::normalize(std::path::Path::new(path)).to_string_lossy().into_owned();
        if let Some(existing) = self.spaces.iter().find(|s| model::same_path(&s.path, &path)).map(|s| s.id.clone()) {
            return self.switch_ws(&existing, window, cx);
        }
        if self.spaces.len() >= model::MAX_WORKSPACES {
            return self.notice(format!("작업 공간은 {}개까지입니다", model::MAX_WORKSPACES), cx);
        }
        let taken: Vec<String> = self.spaces.iter().map(|s| s.id.clone()).collect();
        let mut space = model::new_space(&path, &taken, self.spaces.len());
        // Its new tabs start with the last accounts picked (mine's startingAccounts).
        space.accounts = Some(self.starting_accounts());
        self.active_ws = space.id.clone();
        self.spaces.push(space);
        self.save_soon(cx);
        // Its home first: if no shell can start (32 open, or it fails), the new workspace shows its home, not the
        // last workspace's terminal under the new one's name.
        self.activate(None, window, cx);
        self.new_tab(window, cx);
        cx.notify();
    }

    /// "작업 공간 이름" with the name typed into a box (mine's promptBox).
    pub fn ask_rename_ws(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.space(id).map(|s| s.name.clone()) else { return };
        let input = cx.new(|cx| TextInput::new(&name, "", window, cx));
        let sub = cx.subscribe_in(&input, window, |ws, _, ev: &InputEvent, window, cx| match ev {
            InputEvent::Submit { .. } => ws.choose(ws.modal_at, window, cx),
            InputEvent::Cancel => ws.answer(false, window, cx),
            _ => {}
        });
        self.open_modal(overlays::Modal::Prompt { title: "작업 공간 이름", ok: "바꾸기", input: input.clone(), then: Prompted::RenameWs(id.to_string()), _sub: sub }, window, cx);
        input.update(cx, |i, cx| i.focus_all(window, cx));
    }

    pub(super) fn prompted(&mut self, then: Prompted, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        match then {
            Prompted::AddAccount(v) => {
                if !text.trim().is_empty() {
                    self.add_account(v, text, window, cx);
                }
            }
            Prompted::RenameWs(id) => {
                let name: String = text.trim().chars().take(64).collect();
                if let Some(s) = self.spaces.iter_mut().find(|s| s.id == id)
                    && !name.is_empty()
                {
                    s.name = name;
                    self.save_soon(cx);
                    cx.notify();
                }
            }
        }
    }

    /// 목록에서 빼기: its tabs close (asked first when it has any), the window stays (mine's closeWs).
    pub(super) fn ask_close_ws(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.spaces.len() <= 1 {
            return;
        }
        let Some(s) = self.space(id) else { return };
        let tabs = self.tabs.iter().filter(|t| t.ws == id).count();
        if tabs > 0 {
            let text = format!("{}의 탭 {tabs}개를 닫고 목록에서 뺄까요?", s.name);
            let m = overlays::Modal::Confirm { text, detail: Some(s.path.clone()), ok: "닫기", also: None, then: overlays::Then::CloseWs(id.to_string()) };
            return self.open_modal(m, window, cx);
        }
        self.close_ws(id, window, cx);
    }

    pub(super) fn close_ws(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.spaces.len() <= 1 || self.space(id).is_none() {
            return;
        }
        self.spaces.retain(|s| s.id != id);
        self.chat_ws_closed(id);
        self.chat_cards_gone(window, cx);
        self.ws_tab.remove(id);
        self.ws_branch.remove(id);
        // Away first (to the first workspace), then its tabs close; closing the last tabs never closes the window.
        if self.active_ws == id {
            let first = self.spaces[0].id.clone();
            self.switch_ws(&first, window, cx);
        }
        while let Some(i) = self.tabs.iter().position(|t| t.ws == id) {
            self.close_tab(i, window, cx);
        }
        self.save_soon(cx);
        cx.notify();
    }

    pub(super) fn copy_ws_path(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(s) = self.space(id) {
            cx.write_to_clipboard(ClipboardItem::new_string(s.path.clone()));
        }
    }

    /// Ctrl+Shift+B: the narrow strip or the wide sidebar.
    pub fn toggle_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_wide = !self.sidebar_wide;
        // (It hangs from a pane's header, which moves.)
        self.close_programs(cx);
        self.tracks_sync(cx);
        self.save_soon(cx);
        self.refocus(window, cx);
        cx.notify();
    }

    fn saved(&self) -> Saved {
        Saved { sidebar_expanded: self.sidebar_wide, active: self.active_ws.clone(), spaces: self.spaces.clone() }
    }

    /// Saves 700 ms after the last change (many changes in a row write once; each change starts the wait again).
    pub(super) fn save_soon(&mut self, cx: &mut Context<Self>) {
        if !persist() {
            return;
        }
        self.save_pending = true;
        // A newer change replaces the wait (the older task is dropped, so cancelled).
        self.save_task = Some(cx.spawn(async move |ws: WeakEntity<Workspace>, cx: &mut AsyncApp| {
            cx.background_executor().timer(SAVE_AFTER).await;
            let _ = ws.update(cx, |ws, _| ws.save_now());
        }));
    }

    /// The window is closing: a save still waiting is done now; nothing changed, nothing written.
    pub(super) fn save_pending_now(&mut self) {
        if self.save_pending {
            self.save_now();
        }
    }

    /// Writes workspaces.json now (the window closing, or the timer).
    pub fn save_now(&mut self) {
        self.save_task = None;
        if !persist() {
            self.save_pending = false;
            return;
        }
        // A file this run could not read is kept aside first (its workspaces are not lost to the default written here).
        if self.ws_file_unreadable {
            let path = nook::workspaces::path();
            let aside = path.with_extension(format!("json.unreadable-{}", chrono_stamp()));
            match std::fs::copy(&path, &aside) {
                Ok(_) => {
                    crate::log(&format!("workspaces.json could not be read: kept as {}", aside.display()));
                    self.ws_file_unreadable = false;
                }
                // Not kept aside: not written over either (tried again at the next save).
                Err(e) if path.exists() => {
                    crate::log(&format!("workspaces.json could not be kept aside: {e}"));
                    return;
                }
                Err(_) => self.ws_file_unreadable = false,
            }
        }
        // Still pending after a failed write: closing tries again.
        match nook::workspaces::save(&nook::workspaces::path(), &model::serialize(&self.saved())) {
            Ok(()) => self.save_pending = false,
            Err(e) => crate::log(&format!("workspaces not saved: {e}")),
        }
    }

    /// After panes of workspace `ws` closed: its remembered branch follows the panes left (gone when they all say
    /// none; kept when none is left).
    pub(super) fn reconcile_branch(&mut self, ws: &str) {
        let panes: Vec<&Pane> = self.tabs.iter().filter(|t| t.ws == ws).flat_map(|t| t.root.pane_ids()).filter_map(|p| self.panes.get(&p)).collect();
        if panes.is_empty() {
            return;
        }
        match panes.iter().find_map(|p| p.branch.clone()) {
            Some(b) => {
                self.ws_branch.insert(ws.to_string(), b);
            }
            None => {
                self.ws_branch.remove(ws);
            }
        }
    }
}
