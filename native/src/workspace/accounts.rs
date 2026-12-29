//! Accounts (mine's ui/statusbar.js account half and src/app.rs spawn): which Claude / Codex account new tabs of a
//! workspace use (kept per workspace, the last pick seeds a new one), the environment each tab starts with (the
//! account folder variables, MINE_SETTINGS / MINE_PANE / MINE_RUN), PowerShell tabs that follow a later pick
//! (accounts::SHELL_SETUP and the workspace's live file), the account menu and adding an account.

use super::*;
use crate::text_input::{InputEvent, TextInput};
use nook::accounts::{self, Account, Selected, Vendor};
use serde_json::Value;

const VENDORS: [(Vendor, &str); 2] = [(Vendor::Claude, "Claude"), (Vendor::Codex, "Codex")];

/// "default" shows as 기본 (mine's displayName).
pub(super) fn display_name(name: &str) -> String {
    if name == "default" { "기본".into() } else { name.to_string() }
}

/// What a pane was started with (shown in its head, the status bar), and whether it follows later picks.
#[derive(Clone, Default)]
pub struct PaneAccounts {
    pub claude: Option<String>,
    pub codex: Option<String>,
    pub follows: bool,
    /// Opened with an account of its own (a usage chip's): later picks leave it alone.
    pub pinned: bool,
}

impl PaneAccounts {
    pub fn get(&self, v: Vendor) -> Option<&str> {
        match v {
            Vendor::Claude => self.claude.as_deref(),
            Vendor::Codex => self.codex.as_deref(),
        }
    }
}

/// Whether account files may be read and written: always for real, in a test run only when its runner made a fake
/// Headroom folder and home for it (NOOK_SMOKE_ACCOUNTS=1 with HEADROOM_HOME; an inherited HEADROOM_HOME alone
/// may be the user's own).
pub(super) fn accounts_real() -> bool {
    crate::smoke::name().is_none() || (nook::paths::env("NOOK_SMOKE_ACCOUNTS").is_some_and(|v| v == "1") && nook::paths::env("HEADROOM_HOME").is_some())
}

/// Headroom's account list; a test run without its fixture never reads the user's: the default accounts only.
pub(super) fn account_list() -> Result<Vec<Account>, String> {
    if !accounts_real() {
        return accounts::parse(None);
    }
    accounts::list()
}

/// A non-default account gets the default folder's shared setup (settings, skills…; never sign-in files) before a
/// tool starts in it (mine: at spawn and when picked for open tabs).
pub(super) fn provision(a: &Account) {
    if a.is_default || !accounts_real() {
        return;
    }
    let r = accounts::share::provision(a.vendor, &a.vendor.default_dir(), &a.dir);
    if !r.errors.is_empty() {
        crate::log(&format!("account {}: {}", a.name, r.errors.join("; ")));
    }
}

impl Workspace {
    /// The account list (Headroom's accounts.toml) read again: Headroom's own window edits it too.
    pub(super) fn reload_accounts(&mut self, cx: &mut Context<Self>) {
        match account_list() {
            Ok(list) => self.accounts = list,
            Err(e) => {
                // Unreadable from the start: the default accounts (mine), never none at all.
                if self.accounts.is_empty() {
                    self.accounts = accounts::parse(None).unwrap_or_default();
                }
                if self.account_warnings.insert(e.clone()) {
                    self.notice(e, cx);
                }
            }
        }
        self.share_accounts(cx);
        self.tracks_sync(cx);
    }

    /// `name` if `vendor` has such an account, else its default (or first) one.
    fn listed(&self, vendor: Vendor, name: Option<&str>) -> Option<String> {
        let of_v = || self.accounts.iter().filter(move |a| a.vendor == vendor);
        name.and_then(|n| of_v().find(|a| a.name == n)).or_else(|| of_v().find(|a| a.is_default)).or_else(|| of_v().next()).map(|a| a.name.clone())
    }

    /// The account new tabs of `vendor` use in workspace `ws` (its own pick, else the last pick anywhere).
    pub fn selected_name(&self, vendor: Vendor, ws: &str) -> Option<String> {
        let own = self.space(ws).and_then(|s| s.accounts.as_ref()).and_then(|a| a.get(vendor.key())).and_then(Value::as_str).map(str::to_string);
        match own {
            Some(n) => self.listed(vendor, Some(&n)),
            None => self.listed(vendor, self.selected.get(vendor)),
        }
    }

    /// What a new workspace starts with: the last picks.
    pub(super) fn starting_accounts(&self) -> serde_json::Map<String, Value> {
        let mut m = serde_json::Map::new();
        for (v, _) in VENDORS {
            if let Some(n) = self.listed(v, self.selected.get(v)) {
                m.insert(v.key().into(), Value::String(n));
            }
        }
        m
    }

    /// The accounts a pane started in workspace `ws` gets; a non-default one shares the default folder's settings
    /// (accounts::share::provision, as mine; not in a test run without its own fake Headroom).
    pub(super) fn chosen_accounts(&mut self, ws: &str, cx: &mut Context<Self>) -> Vec<Account> {
        // A usage chip's launch read the list just now and found its account: not again (it could go in between).
        if self.launch_account.is_none() {
            self.reload_accounts(cx);
        }
        let chosen: Vec<Account> = VENDORS
            .iter()
            .filter_map(|(v, _)| {
                // A usage chip's account, for this tab alone (launch_as checked it is listed); else the workspace's pick.
                let name = match &self.launch_account {
                    Some((lv, n)) if lv == v => n.clone(),
                    _ => self.selected_name(*v, ws)?,
                };
                self.accounts.iter().find(|a| a.vendor == *v && a.name == name).cloned()
            })
            .collect();
        for a in &chosen {
            provision(a);
        }
        chosen
    }

    /// The environment a new pane in workspace `ws` starts with, whether a PowerShell there follows later picks (the
    /// caller adds SHELL_SETUP), and what it shows.
    pub(super) fn launch_for(&mut self, id: PaneId, ws: &str, kind: Kind, cx: &mut Context<Self>) -> (Vec<(String, String)>, bool, PaneAccounts) {
        let chosen = self.chosen_accounts(ws, cx);
        let refs: Vec<&Account> = chosen.iter().collect();
        // A MINE_ACCOUNTS / MINE_PANE / MINE_RUN / MINE_SETTINGS from another mine (started from one of its tabs) must
        // not point here.
        // Both tools' folder variables go whatever was chosen (an inherited CODEX_HOME must not pick the account).
        let base = std::env::vars().filter(|(k, _)| !Vendor::ALL.iter().any(|v| k.eq_ignore_ascii_case(v.env_var())));
        let mut env: Vec<(String, String)> = accounts::launch_env(base, &refs)
            .into_iter()
            .filter(|(k, _)| ![accounts::LIVE_VAR, "MINE_SETTINGS", "MINE_PANE", "MINE_RUN"].iter().any(|v| k.eq_ignore_ascii_case(v)))
            .collect();
        env.push(("MINE_SETTINGS".into(), nook::config::path().display().to_string()));
        env.push(("MINE_PANE".into(), id.to_string()));
        env.push(("MINE_RUN".into(), self.run_id.clone()));
        let name_of = |v: Vendor| chosen.iter().find(|a| a.vendor == v).map(|a| a.name.clone());
        let mut shown = PaneAccounts { claude: name_of(Vendor::Claude), codex: name_of(Vendor::Codex), follows: false, pinned: self.launch_account.is_some() };
        // A PowerShell tab follows the workspace's later picks (SHELL_SETUP reads the live file before claude/codex);
        // a file that could not be brought up to date: the tab keeps what it starts with.
        if kind == Kind::Shell && self.shell_follows && self.launch_account.is_none() {
            let live = accounts::live_file(ws);
            match accounts::write_live(&live, &refs) {
                Ok(()) => {
                    env.push((accounts::LIVE_VAR.into(), live.display().to_string()));
                    shown.follows = true;
                    // The file now holds these for every PowerShell tab of the workspace (one that missed a pick
                    // when the file could not be written gets it too): they show it.
                    let tabs: Vec<u32> = self.tabs.iter().filter(|t| t.ws == ws).map(|t| t.id).collect();
                    for p in self.panes.values_mut().filter(|p| tabs.contains(&p.tab) && p.accounts.follows) {
                        (p.accounts.claude, p.accounts.codex) = (shown.claude.clone(), shown.codex.clone());
                    }
                }
                Err(e) => crate::log(&format!("live accounts for {ws}: {e}")),
            }
        }
        let follows = shown.follows;
        (env, follows, shown)
    }

    /// Picks `name` for new `vendor` tabs of the workspace in front (and the next new workspace); its open
    /// PowerShell tabs take it at their next claude/codex (mine's selectAccount), and Claude Code already running
    /// there moves over to it (switch.rs).
    pub fn select_account(&mut self, vendor: Vendor, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let shells = self.pick_account(vendor, name, cx);
        if vendor == Vendor::Claude {
            let ws = self.active_ws.clone();
            self.move_sessions(&ws, shells, window, cx);
        }
    }

    /// The pick alone: new tabs and the next claude/codex of open PowerShell tabs (an account just added, not signed
    /// in yet, must not take running sessions).
    /// False when the open PowerShell tabs could not be told (their next claude would start with the old account).
    fn pick_account(&mut self, vendor: Vendor, name: &str, cx: &mut Context<Self>) -> bool {
        let ws = self.active_ws.clone();
        // Workspaces that still go by the last pick (the first one, ones saved before picks were per workspace) keep
        // what they use now: a pick here must not move them.
        let others: Vec<(String, String)> = self.spaces.iter().filter(|s| s.id != ws).filter_map(|s| Some((s.id.clone(), self.selected_name(vendor, &s.id)?))).collect();
        for (id, n) in others {
            if let Some(s) = self.spaces.iter_mut().find(|s| s.id == id) {
                s.accounts.get_or_insert_with(Default::default).entry(vendor.key()).or_insert(Value::String(n));
            }
        }
        let start = self.starting_accounts();
        if let Some(s) = self.spaces.iter_mut().find(|s| s.id == ws) {
            let a = s.accounts.get_or_insert(start);
            a.insert(vendor.key().into(), Value::String(name.to_string()));
        }
        self.selected.set(vendor, Some(name.to_string()));
        if accounts_real() {
            accounts::save_selected(&self.selected);
        }
        let told = self.follow_pick(&ws, vendor, name, cx);
        self.save_soon(cx);
        cx.notify();
        told
    }

    /// Open PowerShell tabs of workspace `ws` take the pick at their next claude/codex (the live file) and show it;
    /// when the file could not be written they keep what they had, and the user hears new tabs only get it.
    fn follow_pick(&mut self, ws: &str, vendor: Vendor, name: &str, cx: &mut Context<Self>) -> bool {
        let Some(a) = self.accounts.iter().find(|a| a.vendor == vendor && a.name == name).cloned() else { return false };
        provision(&a);
        if let Err(e) = accounts::write_live(&accounts::live_file(ws), &[&a]) {
            crate::log(&format!("live accounts for {ws}: {e}"));
            self.notice("열린 탭에는 계정을 못 넘겼어요. 새 탭부터 바뀌어요".to_string(), cx);
            return false;
        }
        let tabs: Vec<u32> = self.tabs.iter().filter(|t| t.ws == ws).map(|t| t.id).collect();
        for p in self.panes.values_mut().filter(|p| tabs.contains(&p.tab) && p.accounts.follows) {
            match vendor {
                Vendor::Claude => p.accounts.claude = Some(name.to_string()),
                Vendor::Codex => p.accounts.codex = Some(name.to_string()),
            }
        }
        true
    }

    /// "+ Claude 계정 추가": its name asked (mine's promptBox), then made, picked, and its login opened in a new tab.
    pub fn ask_add_account(&mut self, vendor: Vendor, window: &mut Window, cx: &mut Context<Self>) {
        let label = VENDORS.iter().find(|(v, _)| *v == vendor).map_or("", |(_, l)| *l);
        let n = self.accounts.iter().filter(|a| a.vendor == vendor).count() + 1;
        let input = cx.new(|cx| TextInput::new(&format!("{label} {n}"), "", window, cx));
        let sub = cx.subscribe_in(&input, window, |ws, _, ev: &InputEvent, window, cx| match ev {
            InputEvent::Submit { .. } => ws.choose(ws.modal_at, window, cx),
            InputEvent::Cancel => ws.answer(false, window, cx),
            _ => {}
        });
        let title = match vendor {
            Vendor::Claude => "Claude 계정 이름",
            Vendor::Codex => "Codex 계정 이름",
        };
        self.open_modal(overlays::Modal::Prompt { title, ok: "추가", input: input.clone(), then: spaces::Prompted::AddAccount(vendor), _sub: sub }, window, cx);
        input.update(cx, |i, cx| i.focus_all(window, cx));
    }

    pub(super) fn add_account(&mut self, vendor: Vendor, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        // A test run without its fake Headroom folder must not make folders or touch the user's accounts.toml.
        if !accounts_real() {
            return self.notice("시험 실행에서는 계정을 만들지 않습니다".to_string(), cx);
        }
        match accounts::add(vendor, name.trim()) {
            Ok(a) => {
                self.reload_accounts(cx);
                self.pick_account(vendor, &a.name, cx);
                // Its login, in a new tab of that account (not in a test run: no real tool there).
                if crate::smoke::name().is_none() {
                    let shell = self.new_tab(window, cx);
                    if let Some(e) = shell.and_then(|id| self.engine(id)) {
                        e.write(format!("{}\r", vendor.login_command()).as_bytes());
                    }
                }
            }
            Err(e) => self.notice(format!("계정을 못 만들었습니다: {e}"), cx),
        }
    }

    /// The account menu (the status bar's button, a usage chip, a start row): which account new tabs use, + add,
    /// and a new tab with them (mine's accountMenu).
    pub fn account_menu(&mut self, only: Option<Vendor>, at: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        self.account_menu_for(only, None, at, cx);
    }

    /// The account menu opened from one account's usage chip: its reset row is that account's (not the one picked
    /// for new tabs).
    pub fn account_menu_for(&mut self, only: Option<Vendor>, chip: Option<String>, at: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        self.reload_accounts(cx);
        let ws_label = match self.active_space() {
            Some(s) if self.spaces.len() > 1 => format!("{} ", s.name),
            _ => String::new(),
        };
        let mut items = Vec::new();
        for (v, label) in VENDORS.iter().filter(|(v, _)| only.is_none_or(|o| o == *v)) {
            if !items.is_empty() {
                items.push(overlays::MenuItem::Sep);
            }
            items.push(overlays::MenuItem::Header(format!("{label} · {ws_label}쓸 계정")));
            let sel = self.selected_name(*v, &self.active_ws);
            for a in self.accounts.iter().filter(|a| a.vendor == *v) {
                let mark = if sel.as_deref() == Some(a.name.as_str()) { "✓ " } else { "\u{3000}" };
                items.push(overlays::MenuItem::Pick(format!("{mark}{}", display_name(&a.name)), *v, a.name.clone()));
            }
            items.push(overlays::MenuItem::Add(format!("+ {label} 계정 추가"), *v));
            // A chip's own account (one taken off the list since: no reset row, never another account's).
            let target = match &chip {
                Some(n) => self.accounts.iter().any(|a| a.vendor == *v && a.name == *n).then(|| n.clone()),
                None => sel,
            };
            if !crate::COMPANY
                && let Some(t) = &target
            {
                items.push(self.reset_row(*v, t));
            }
        }
        let keys = self.keymap.working("new-tab").into_iter().next().unwrap_or_default();
        items.push(overlays::MenuItem::Sep);
        items.push(overlays::MenuItem::NewTab("이 계정으로 새 탭".into(), keys));
        self.open_menu_items(at, items, cx);
    }

    /// The status bar's account text for the focused pane (what it started with) and, when new tabs would differ,
    /// "→ 새 탭 …" (mine's renderStatus).
    pub fn account_text(&self) -> String {
        let pane = self.focused().and_then(|id| self.panes.get(&id));
        let ws = self.active_ws.clone();
        let started = |v: Vendor| pane.and_then(|p| p.accounts.get(v).map(str::to_string)).or_else(|| self.selected_name(v, &ws));
        let mut text = VENDORS.iter().map(|(v, l)| format!("{l} {}", display_name(&started(*v).unwrap_or_else(|| "default".into())))).collect::<Vec<_>>().join(" · ");
        let next: Vec<String> = VENDORS
            .iter()
            .filter_map(|(v, l)| {
                let sel = self.selected_name(*v, &ws)?;
                (Some(&sel) != started(*v).as_ref()).then(|| format!("{l} {}", display_name(&sel)))
            })
            .collect();
        if !next.is_empty() {
            text.push_str(&format!(" → 새 탭 {}", next.join(" · ")));
        }
        text
    }

    /// The accounts the pane started with that are not the default ones (its head's chip), and both for a tooltip.
    pub(super) fn pane_account_chip(&self, p: &Pane) -> Option<String> {
        let named = |n: Option<&str>| n.filter(|n| *n != "default").map(str::to_string);
        let mine: Vec<String> = match p.kind {
            Kind::Claude => named(p.accounts.get(Vendor::Claude)).into_iter().collect(),
            Kind::Codex => named(p.accounts.get(Vendor::Codex)).into_iter().collect(),
            Kind::Agy | Kind::Opencode => Vec::new(),
            Kind::Shell => [named(p.accounts.get(Vendor::Claude)), named(p.accounts.get(Vendor::Codex))].into_iter().flatten().collect(),
        };
        let mut uniq: Vec<String> = Vec::new();
        for n in mine {
            if !uniq.contains(&n) {
                uniq.push(n);
            }
        }
        (!uniq.is_empty()).then(|| uniq.join(" · "))
    }

    /// What pane `id` started with: (claude, codex, follows). For smokes.
    pub fn pane_accounts(&self, id: PaneId) -> Option<(Option<String>, Option<String>, bool)> {
        let a = &self.panes.get(&id)?.accounts;
        Some((a.claude.clone(), a.codex.clone(), a.follows))
    }

    /// The selection as mine keeps it (for smokes).
    pub fn accounts_state(&self) -> (Vec<String>, Selected) {
        (self.accounts.iter().map(|a| format!("{}:{}", a.vendor.key(), a.name)).collect(), self.selected.clone())
    }
}
