//! Shared application state machine: menus, local + network play,
//! trade/build/mortgage menus, rules, shoutbox. Platform shells
//! (desktop window, browser canvas) feed input and render output;
//! all game-agnostic logic lives here so both behave identically.

use crate::game::{Auction, BOARD, FreeParkingRule, Game, Kind, Language, Phase, Rules};
use crate::netcommon::{parse_server_addr, FirstCmd, NetClient, NetCmd, NetEvent};
use crate::protocol::GameInfo;
use crate::ui;
use std::sync::{Arc, Mutex};
pub const W: usize = 1280;
pub const H: usize = 800;

/// How long the token must have stood on the property before the BUY card
/// pops up, so it never appears while the pawn is still hopping over.
pub const BUY_POPUP_DELAY: f32 = 0.35;

/// Token walk animation: the pawn hops along `path` (tile indices, first =
/// start tile, last = landing tile). Game state already holds the final
/// position; the scene draws this pawn at the interpolated spot instead.
pub struct MoveAnim {
    pub pi: usize,
    pub path: Vec<usize>,
    pub step_dur: f32,
    pub t: f32,
}

pub fn snap_positions(g: &Game) -> [usize; 4] {
    let mut v = [0usize; 4];
    for (i, p) in g.players.iter().enumerate() { v[i] = p.pos; }
    v
}

/// The FOR SALE card's visibility gate. Shared by the layout (docking +
/// shoutbox shift) and the hit test, so clicks land where the card is
/// actually drawn. Same conditions as the buy_showing tuple in both paths.
pub fn buy_card_up(app: &App) -> bool {
    let Some(g) = app.game.as_ref() else { return false };
    let my_seat_turn = !app.net.net_active || g.current == app.net.seat;
    g.phase == Phase::Buy && g.buy_space.is_some() && !g.cur().is_ai()
        && my_seat_turn && app.anim.is_none() && app.buy_wait >= BUY_POPUP_DELAY
}

/// An auction is running: the auction card docks where the FOR SALE card
/// docks, so the shoutbox shifts up the same way.
pub fn auc_up(app: &App) -> bool {
    app.game.as_ref().map(|g| g.phase == Phase::Auction).unwrap_or(false)
}

/// May the local player act in the running auction?
pub fn auc_my_turn(app: &App) -> bool {
    let Some(g) = app.game.as_ref() else { return false };
    let Some(a) = g.auction.as_ref() else { return false };
    if app.net.net_active { a.turn == app.net.seat } else { g.players[a.turn].kind == Kind::Human }
}

/// Bid amount for a +step button: open at the step, otherwise raise over it.
pub fn auc_bid_amount(g: &Game, step: u32) -> u32 {
    let base = g.auction.as_ref().map(|a| a.high_bid).unwrap_or(0);
    if base == 0 { step } else { base + step }
}

/// One auction intention: sent to the server in net games, applied to the
/// local game otherwise. The server / engine re-validates everything.
pub fn auc_act(app: &mut App, amount: Option<u32>) {
    if !auc_my_turn(app) || app.anim.is_some() { return; }
    if app.net.net_active {
        net_send(app, NetCmd::Auction { amount });
    } else if let Some(g) = app.game.as_mut() {
        if let Some(a) = g.auction.as_ref() {
            g.auction_action(a.turn, amount);
        }
    }
}

/// Escape-key action. Returns true when nothing is open to abandon and the
/// program should quit (i.e. we are sitting on the start menu).
pub fn escape_press(app: &mut App) -> bool {
    // 1) an open sub-menu closes first
    if app.opt_open || app.build_menu || app.mort_menu || app.trade.open {
        app.opt_open = false;
        app.build_menu = false;
        app.mort_menu = false;
        trade_clear(app);
        return false;
    }
    // 2) a running local game next to a live network session: park the local
    //    game in the save slot and open the lobby panel - the connection SURVIVES
    if app.game.is_some() && app.net.connected && !app.net.net_active {
        park_local_for_net(app);
        return false;
    }
    // 3) lobby panel open: close it back to the menu, the connection lives on
    if app.net.connected && !app.net.net_active && app.net.screen == NetScreen::Panel {
        app.net.screen = NetScreen::Off;
        return false;
    }
    // 4) in play (local or net) abandon back to the start menu
    if app.game.is_some() || app.net.net_active || app.net.connected {
        if app.net.connected {
            net_disconnect(app);
        } else {
            app.game = None;
            app.anim = None;
            app.focus = 0.0;
            app.last_move = None;
        }
        trade_clear(app);
        return false;
    }
    // 5) nothing to abandon: quitting is allowed
    true
}

/// The green "network waiting" strip line shown over a local game. One
/// source of truth for the draw code, the click test and the hover state.
pub fn net_waiting_line(app: &App) -> String {
    let rc = app.net.ready_count();
    if rc >= app.net.max_players {
        format!("NETWORK: '{}' - ALL PLAYERS READY", app.net.room)
    } else {
        format!("NETWORK: '{}' - WAITING FOR PLAYERS ({}/{})", app.net.room, rc, app.net.max_players)
    }
}

/// Park a running local game into the save slot and open the lobby panel.
/// The network connection is kept alive (strip click + Escape use this).
pub fn park_local_for_net(app: &mut App) {
    if let Some(loc) = app.game.take() {
        app.local_saved = Some(loc);
    }
    app.anim = None;
    app.focus = 0.0;
    app.last_move = None;
    app.mort_menu = false;
    app.build_menu = false;
    app.opt_open = false;
    trade_clear(app);
    app.net.screen = NetScreen::Panel;
    app.net.popup = None;
}

/// "Later" on the resume popup: keep the parked game, just close the popup.
/// (The old behaviour threw the save away; it now re-offers on the menu.)
pub fn net_keep_saved(app: &mut App) {
    app.net.popup = None;
    app.resume_prompt_t = app.time;
}

/// Cycle the free-parking house rule: tax pot -> bank bonus -> official.
pub fn cycle_fp(r: FreeParkingRule) -> FreeParkingRule {
    match r {
        FreeParkingRule::TaxPot => FreeParkingRule::BankBonus,
        FreeParkingRule::BankBonus => FreeParkingRule::Official,
        FreeParkingRule::Official => FreeParkingRule::TaxPot,
    }
}

/// Flip one house-rule toggle. In a joined net lobby the room's rules are
/// server-authoritative: ask the server, it broadcasts the new lobby to
/// everybody. Otherwise the toggle edits the local start-menu rules.
pub fn toggle_rules(app: &mut App, row: usize) {
    if app.net.connected && !app.net.room.is_empty() && !app.net.net_active {
        let mut r = app.net.rules;
        match row {
            0 => r.auctions = !r.auctions,
            1 => r.go_landing_bonus = !r.go_landing_bonus,
            2 => r.unlimited_housing = !r.unlimited_housing,
            3 => r.allow_uneven_build = !r.allow_uneven_build,
            4 => r.free_parking = cycle_fp(r.free_parking),
            _ => {}
        }
        net_send(app, NetCmd::SetRules(r));
    } else {
        match row {
            0 => app.rules.auctions = !app.rules.auctions,
            1 => app.rules.go_landing_bonus = !app.rules.go_landing_bonus,
            2 => app.rules.unlimited_housing = !app.rules.unlimited_housing,
            3 => app.rules.allow_uneven_build = !app.rules.allow_uneven_build,
            4 => app.rules.free_parking = cycle_fp(app.rules.free_parking),
            _ => {}
        }
    }
}

/// Surface the opening toss at game start: the winner line becomes a top
/// pill for a few seconds, so the "highest throw" is visible in local AND
/// network games instead of hiding in the log.
pub fn note_toss(app: &mut App) {
    let Some(g) = app.game.as_ref() else { return };
    if g.turn_no != 0 { return; }
    if let Some(line) = g.log.iter().rev().find(|l| l.ends_with("TAKES THE FIRST TURN!")) {
        app.toss_note = line.clone();
        app.toss_t = 4.5;
    }
}

/// Compare positions before/after a game action and build a walk animation
/// for whoever moved. Teleports (big card jumps, straight-to-jail) skip it.
pub fn make_anim(g: &Game, before: &[usize; 4]) -> Option<MoveAnim> {
    for pi in 0..g.players.len() {
        if !g.players[pi].alive { continue; }
        let old = before[pi];
        let new = g.players[pi].pos;
        if old == new { continue; }
        let fw = (new + 40 - old) % 40;
        let bw = (old + 40 - new) % 40;
        let path: Vec<usize>;
        if new == 10 && g.players[pi].in_jail && old != 10 {
            // sent to jail: only a short shuffle to the jail box reads right
            if fw > 3 { continue; }
            path = (0..=fw).map(|k| (old + k) % 40).collect();
        } else if fw >= 1 && fw <= 20 {
            path = (0..=fw).map(|k| (old + k) % 40).collect();
        } else if bw >= 1 && bw <= 5 {
            path = (0..=bw).rev().map(|k| (old + 40 - k) % 40).collect(); // GO BACK 3 cards
        } else {
            continue; // teleport
        }
        let steps = path.len() - 1;
        let step_dur = if steps <= 12 { 0.16 } else { 2.2 / steps as f32 };
        return Some(MoveAnim { pi, path, step_dur, t: 0.0 });
    }
    None
}

pub struct App {
    pub count: usize,
    pub kinds: [Kind; 4],
    pub sel: usize,
    pub lang: Language,
    pub game: Option<Game>,
    pub preview: Game,
    pub cam_azim: f32,
    pub cam_elev: f32,
    pub cam_dist: f32,
    pub cam_auto: bool,
    pub focus: f32,
    pub last_move: Option<(usize, f32, f32)>,
    pub ai_timer: f32,
    pub time: f32,
    pub build_cycle: usize,

    pub mort_menu: bool,
    pub build_menu: bool,
    pub mort_sel: usize,
    pub opt_open: bool,
    /// House rules for LOCAL games (set via the RULES button / menu).
    /// Network games take their rules from the server room instead.
    pub rules: Rules,
    /// House-rules menu open (local start menu or net lobby).
    pub rules_menu: bool,
    pub trade: TradeState,
    pub net: NetState,
    /// A local game paused because the network game took over.
    pub local_saved: Option<Game>,
    /// app.time of the last resume-popup offer/dismiss (re-offer cooldown)
    pub resume_prompt_t: f32,
    pub keyq: KeyChars,
    pub anim: Option<MoveAnim>,
    /// Seconds the current player has stood on a buyable property with the
    /// walk finished; the BUY card only appears once this reaches
    /// BUY_POPUP_DELAY (reset to 0 while walking or when not buyable).
    pub buy_wait: f32,
    /// opening-toss announcement shown as a top pill at game start
    pub toss_note: String,
    pub toss_t: f32,
    pub quit: bool,
}

/// Typed-character queue: platform shells push chars (minifb callback,
/// DOM key events), the input layer drains them per frame.
#[derive(Clone, Default)]
pub struct KeyChars(pub Arc<Mutex<Vec<char>>>);
impl KeyChars {
    pub fn push(&self, c: char) { self.0.lock().unwrap().push(c); }
    pub fn take(&self) -> Vec<char> { std::mem::take(&mut *self.0.lock().unwrap()) }
    pub fn clear(&self) { self.0.lock().unwrap().clear(); }
}
pub fn net_field_limit(f: usize) -> usize { match f { 0 => 64, 1 => 5, 2 => 16, _ => 24 } }

pub fn net_field_ok(f: usize) -> fn(char) -> bool {
    match f {
        0 => |c: char| c.is_ascii_graphic() && c != ' ',
        1 => |c: char| c.is_ascii_digit(),
        2 => |c: char| c.is_ascii_alphanumeric() || c == ' ' || c == '-',
        _ => |c: char| c.is_ascii_alphanumeric() || c == ' ' || c == '.',
    }
}

pub fn net_field_mut<'a>(app: &'a mut App, f: usize) -> &'a mut String {
    match f {
        0 => &mut app.net.addr,
        1 => &mut app.net.port,
        2 => &mut app.net.name,
        _ => &mut app.net.game,
    }
}

/// State of the trade menu (opened with T during your turn).
pub struct TradeState {
    pub open: bool,
    pub await_resp: bool,   // waiting for the human partner to answer Y/N
    pub target: usize,      // trade partner index
    pub give: Vec<usize>,   // spaces you offer
    pub get: Vec<usize>,    // spaces you request
    pub cash_out: u32,      // cash you add
    pub cash_in: u32,       // cash partner adds
}

impl TradeState {
    pub fn fresh() -> TradeState {
        TradeState { open: false, await_resp: false, target: 0, give: Vec::new(), get: Vec::new(), cash_out: 0, cash_in: 0 }
    }
}

pub fn trade_clear(app: &mut App) {
    app.trade = TradeState::fresh();
}

/// Clear the current offer and pick the first living opponent as partner.
pub fn trade_reset(app: &mut App) {
    app.trade.await_resp = false;
    app.trade.give.clear();
    app.trade.get.clear();
    app.trade.cash_out = 0;
    app.trade.cash_in = 0;
    if let Some(g) = app.game.as_ref() {
        let n = g.players.len();
        let mut t = g.current;
        for k in 1..=n {
            let i = (g.current + k) % n;
            if g.players[i].alive { t = i; break; }
        }
        app.trade.target = t;
    }
}

pub fn trade_cycle_target(app: &mut App, dir: i32) {
    if let Some(g) = app.game.as_ref() {
        let n = g.players.len();
        let cur = g.current;
        let mut t = app.trade.target;
        for _ in 0..n {
            t = (t as i64 + dir as i64).rem_euclid(n as i64) as usize;
            if t != cur && g.players[t].alive { break; }
        }
        app.trade.target = t;
    }
    app.trade.give.clear();
    app.trade.get.clear();
    app.trade.cash_out = 0;
    app.trade.cash_in = 0;
}

/// Open the trade menu (T key or options). In a network game the first
/// offer must never be aimed at yourself, so the target is advanced.
pub fn open_trade_menu(app: &mut App) {
    app.trade.open = true;
    app.opt_open = false;
    app.mort_menu = false; app.build_menu = false;
    trade_reset(app);
    if app.net.net_active {
        if let Some(g) = app.game.as_ref() {
            if app.trade.target == g.current {
                trade_cycle_target(app, 1);
            }
        }
    }
}

/// Compact "properties + cash" summary for the trade-offer popup lines.
pub fn offer_summary(spaces: &[usize], cash: u32) -> String {
    let mut s = String::new();
    if !spaces.is_empty() {
        let names: Vec<String> = spaces.iter()
            .map(|&x| BOARD.get(x).map(|b| b.name.to_string()).unwrap_or_else(|| format!("#{}", x)))
            .collect();
        s = names.join(", ");
        if cash > 0 {
            s.push_str(&format!(" + ${}", cash));
        }
    } else if cash > 0 {
        s = format!("${}", cash);
    } else {
        s = "NOTHING".to_string();
    }
    if s.chars().count() > 86 {
        let cut: String = s.chars().take(83).collect();
        s = format!("{}...", cut);
    }
    s
}

/// Send the offer: AI partners answer instantly, human partners get the Y/N screen.
/// In a network game the offer travels to the server instead.
pub fn trade_propose(app: &mut App) {
    let (from, to) = {
        let g = app.game.as_ref().unwrap();
        (g.current, app.trade.target.min(g.players.len() - 1))
    };
    if app.net.net_active {
        // the server owns the game: send the intention, keep waiting for
        // the target's answer (T withdraws the offer)
        net_send(app, NetCmd::TradePropose {
            to,
            give: app.trade.give.clone(),
            get: app.trade.get.clone(),
            cash_out: app.trade.cash_out,
            cash_in: app.trade.cash_in,
        });
        trade_clear(app);
        app.trade.await_resp = true;
        return;
    }
    let err = {
        let g = app.game.as_ref().unwrap();
        g.trade_error(from, to, &app.trade.give, &app.trade.get, app.trade.cash_out, app.trade.cash_in)
    };
    if let Some(e) = err {
        app.game.as_mut().unwrap().log(format!("TRADE: {}", e));
        return;
    }
    let target_ai = app.game.as_ref().unwrap().players[to].is_ai();
    if target_ai {
        let accept = {
            let g = app.game.as_ref().unwrap();
            g.ai_trade_accepts(to, from, &app.trade.give, &app.trade.get, app.trade.cash_out, app.trade.cash_in)
        };
        let g = app.game.as_mut().unwrap();
        if accept {
            g.exec_trade(from, to, &app.trade.give, &app.trade.get, app.trade.cash_out, app.trade.cash_in);
        } else {
            g.log(format!("{} DECLINES THE TRADE.", g.players[to].name));
        }
        trade_clear(app);
    } else {
        app.trade.await_resp = true;
    }
}

/// The human partner answered the pending offer.
pub fn trade_finish(app: &mut App, accept: bool) {
    let (from, to) = {
        let g = app.game.as_ref().unwrap();
        (g.current, app.trade.target.min(g.players.len() - 1))
    };
    let g = app.game.as_mut().unwrap();
    if accept {
        g.exec_trade(from, to, &app.trade.give, &app.trade.get, app.trade.cash_out, app.trade.cash_in);
    } else {
        g.log(format!("{} DECLINES THE TRADE.", g.players[to].name));
    }
    trade_clear(app);
}

// ================= network client state =================

#[derive(Clone, Copy, PartialEq)]
pub enum NetScreen { Off, Menu, Panel }

pub enum NetPopup {
    /// "X joined" - ask whether to leave the local game and enter (Y/N).
    Joined(String),
    /// Passive notice shown after the host pressed START while the lobby
    /// is not full yet: the game waits for the other players to be ready.
    Waiting,
    /// Passive notice: the network game took over; the local game was saved.
    Started,
    /// Ask what to do with a saved local game (after disconnect / back).
    ResumeSaved,
    /// An incoming network trade offer: ACCEPT (Y) or REJECT (N). The
    /// strings are pre-formatted from the game snapshot when the offer
    /// arrives, so rendering needs no board lookup.
    TradeOffer { seat: usize, l1: String, l2: String, l3: String },
    /// Passive notice: a player dropped out of the running network game;
    /// the game continues without them.
    Left(String),
    /// Passive notice: the network game ended early because too few players
    /// remained after a drop.
    Ended(String),
}

/// Everything a popup needs to render, with owned strings so the view can
/// borrow them in the same statement.
pub struct PopupText {
    pub title: &'static str,
    pub l1: String,
    pub l2: String,
    /// optional third detail line (trade offers: the "wants" list)
    pub l3: Option<String>,
    pub buttons: bool,
    pub b0: &'static str,
    pub b1: &'static str,
}

pub struct NetState {
    pub screen: NetScreen,
    // form fields (network menu)
    pub addr: String,
    pub port: String,
    pub name: String,
    pub game: String,
    pub focus: Option<usize>,
    pub max_players: usize,
    /// House rules in force for the hosted/joined room (server-authoritative).
    pub rules: Rules,
    // connection
    pub client: Option<NetClient>,
    pub connecting: bool,
    pub connected: bool,
    pub games: Vec<GameInfo>,
    pub last_list: f32,
    pub status: String,
    pub status_err: bool,
    pub disc_expected: bool,
    pub last_ping: f32,
    // session
    pub room: String,
    pub seat: usize,
    pub host: bool,
    pub host_seat: usize,
    pub started: bool,
    pub net_active: bool,
    pub lobby: Vec<Option<String>>,
    pub prev_lobby: Vec<Option<String>>,
    pub known_seats: usize,
    /// Per-seat ready flags, parallel to lobby seats (from the server).
    pub ready: Vec<bool>,
    pub popup: Option<NetPopup>,
    /// A trade offer that arrived while another popup was up; shown next.
    pub offer_wait: Option<NetPopup>,
    pub pending_state: Option<Game>,
    // ---- shoutbox ----
    /// (name, message) pairs, oldest first, capped.
    pub chat: Vec<(String, String)>,
    /// Box visible? Toggled with C; hidden state persists for the session.
    pub chat_open: bool,
    /// Currently typing into the box?
    pub chat_focus: bool,
    pub chat_input: String,
}

impl NetState {
    pub fn fresh() -> NetState {
        NetState {
            screen: NetScreen::Off,
            addr: String::new(),
            port: "7777".into(),
            name: default_name(),
            game: String::new(),
            focus: None,
            max_players: 2,
            rules: Rules::default(),
            client: None,
            connecting: false,
            connected: false,
            games: Vec::new(),
            last_list: 0.0,
            status: "ENTER A SERVER ADDRESS TO PLAY ONLINE".into(),
            status_err: false,
            disc_expected: false,
            last_ping: 0.0,
            room: String::new(),
            seat: 0,
            host: false,
            host_seat: 0,
            started: false,
            net_active: false,
            lobby: Vec::new(),
            prev_lobby: Vec::new(),
            known_seats: 0,
            ready: Vec::new(),
            popup: None,
            offer_wait: None,
            pending_state: None,
            chat: Vec::new(),
            chat_open: true,
            chat_focus: false,
            chat_input: String::new(),
        }
    }

    /// How many of the configured seats are held by a live, ready player.
    pub fn ready_count(&self) -> usize {
        (0..self.max_players).filter(|&i| {
            self.lobby.get(i).map_or(false, |s| s.is_some())
                && self.ready.get(i).copied().unwrap_or(false)
        }).count()
    }

    pub fn popup_text(&self) -> Option<PopupText> {
        let humans = ui::lobby_humans(&self.lobby);
        match self.popup {
            Some(NetPopup::Joined(ref msg)) => Some(PopupText {
                title: "PLAYERS READY",
                l1: msg.clone(),
                l2: format!("{}/{} PLAYERS - READY TO PLAY?", humans, self.max_players),
                buttons: true,
                b0: "JOIN NETWORK GAME",
                b1: "NOT NOW",
                l3: None,
            }),
            Some(NetPopup::Waiting) => Some(PopupText {
                title: "WAITING",
                l1: "WAITING FOR OTHER PLAYERS TO BE READY".into(),
                l2: format!("{}/{} PLAYERS READY  -  YOU CAN PLAY A LOCAL GAME", self.ready_count(), self.max_players),
                l3: None,
                buttons: false,
                b0: "",
                b1: "",
            }),
            Some(NetPopup::Left(ref m)) => Some(PopupText {
                title: "PLAYER LEFT",
                l1: m.clone(),
                l2: "THE GAME CONTINUES WITHOUT THEM".into(),
                l3: None,
                buttons: false,
                b0: "",
                b1: "",
            }),
            Some(NetPopup::Ended(ref m)) => Some(PopupText {
                title: "GAME OVER",
                l1: m.clone(),
                l2: "THE NETWORK GAME HAS ENDED".into(),
                l3: None,
                buttons: false,
                b0: "",
                b1: "",
            }),
            Some(NetPopup::Started) => Some(PopupText {
                title: "NETWORK GAME",
                l1: "THE NETWORK GAME STARTED".into(),
                l2: "YOUR LOCAL GAME WAS SAVED - RESUME IT AFTERWARDS".into(),
                l3: None,
                buttons: false,
                b0: "",
                b1: "",
            }),
            Some(NetPopup::ResumeSaved) => Some(PopupText {
                title: "SAVED GAME",
                l1: "A LOCAL GAME IS SAVED".into(),
                l2: "RESUME IT NOW OR KEEP IT FOR LATER?".into(),
                buttons: true,
                b0: "RESUME LOCAL GAME",
                b1: "KEEP FOR LATER",
                l3: None,
            }),
            Some(NetPopup::TradeOffer { ref l1, ref l2, ref l3, .. }) => Some(PopupText {
                title: "TRADE OFFER",
                l1: l1.clone(),
                l2: l2.clone(),
                l3: Some(l3.clone()),
                buttons: true,
                b0: "ACCEPT  (Y)",
                b1: "REJECT  (N)",
            }),
            None => None,
        }
    }

}

pub fn default_name() -> String {
    // deliberately generic: never derive a name from the OS user account
    "Player-name".to_string()
}

pub fn net_send(app: &mut App, cmd: NetCmd) {
    if let Some(c) = app.net.client.as_ref() { c.send(cmd); }
}

/// The shoutbox is shown whenever connected to a server (menu, lobby or
/// in a game) unless the player hid it with C.
pub fn shoutbox_visible(app: &App) -> bool {
    app.net.chat_open && (app.net.connected || !app.net.room.is_empty())
}

/// Shoutbox typing: drains the key queue into the input line, Backspace
/// edits, Enter sends. Seated players chat under their seat name (the name
/// field is ignored for them - the server enforces that); browsers must
/// have a name set - no name, no chat.
pub fn net_panel_view(app: &App) -> ui::NetPanelView<'_> {
    ui::NetPanelView {
        room: &app.net.room,
        seat: app.net.seat,
        host_seat: app.net.host_seat,
        host: app.net.host,
        started: app.net.started,
        max_players: app.net.max_players,
        net_active: app.net.net_active,
        status: &app.net.status,
        status_err: app.net.status_err,
        lobby: &app.net.lobby,
        ready: &app.net.ready,
        rules: app.net.rules,
    }
}

/// Hit-test context for the modal house-rules menu (topmost, so everything
/// else is inert). `panel` says whether the lobby panel is underneath.
pub fn rules_menu_hitctx(app: &App, panel: bool) -> ui::HitCtx {
    ui::HitCtx {
                bld: false,
                bld_rows: 0,
        w: W, h: H, buy: false, buy_rect: ui::ig::buy_slot(W, H), end: false,
        mort: false, mort_rows: 0, opt_open: false, game_over: false,
        trade: false, trade_await: false, trade_rows: 0,
        net_popup: false, net_panel: panel, rules_menu: true, auc: false,
        np_host: app.net.host, np_started: app.net.started,
        np_active: app.net.net_active,
        np_humans: ui::lobby_humans(&app.net.lobby),
    }
}

/// Which house-rules set the open rules menu edits: local games use the
/// client-side `rules`, a joined net lobby the server room's rules.
pub fn rules_menu_rules(app: &App) -> Rules {
    if app.net.connected && !app.net.room.is_empty() && !app.net.net_active {
        app.net.rules.clone()
    } else {
        app.rules.clone()
    }
}

pub fn net_panel_action(app: &mut App, a: ui::NetPanelAction) {
    match a {
        ui::NetPanelAction::Start => {
            let host_wants = app.net.ready.get(app.net.host_seat).copied().unwrap_or(false);
            if host_wants {
                // pressing START again cancels the start request
                net_send(app, NetCmd::Ready(false));
                app.net.popup = None;
            } else {
                net_send(app, NetCmd::Start);
                // the server only starts once every seat is live + ready;
                // show the waiting notice unless it is already full
                let full = (0..app.net.max_players).all(|i| {
                    app.net.lobby.get(i).map_or(false, |s| s.is_some())
                        && (i == app.net.host_seat || app.net.ready.get(i).copied().unwrap_or(false))
                });
                if !full && app.net.popup.is_none() {
                    app.net.popup = Some(NetPopup::Waiting);
                }
            }
        }
        ui::NetPanelAction::StartNow => net_send(app, NetCmd::StartNow),
        // the joiner's ready toggle flips MY state
        ui::NetPanelAction::Ready(true) => {
            let mine = app.net.ready.get(app.net.seat).copied().unwrap_or(false);
            net_send(app, NetCmd::Ready(!mine));
        }
        ui::NetPanelAction::Ready(false) => {}
        ui::NetPanelAction::Enter => net_enter_game(app),
        ui::NetPanelAction::Restart => net_send(app, NetCmd::Restart),
        ui::NetPanelAction::Rules => { app.rules_menu = true; }
        ui::NetPanelAction::Players(n) => net_send(app, NetCmd::Players(n)),
        ui::NetPanelAction::Close => { app.net.screen = NetScreen::Off; }
        ui::NetPanelAction::Disc => net_disconnect(app),
    }
}

/// Bring a paused local game back (from the RESUME LOCAL GAME popup).
pub fn net_resume_saved(app: &mut App) {
    if let Some(g) = app.local_saved.take() {
        app.game = Some(g);
        // the resumed game owns the screen: no lobby panel on top of it
        app.net.screen = NetScreen::Off;
        app.anim = None;
        app.focus = 0.0;
        app.mort_menu = false; app.build_menu = false;
        app.opt_open = false;
        trade_clear(app);
        app.cam_azim = 20.0;
        app.cam_elev = 42.0;
        app.cam_dist = 15.0;
    }
    app.net.popup = None;
}



pub fn net_enter_game(app: &mut App) {
    if let Some(g) = app.net.pending_state.take() {
        // a running LOCAL game is paused and saved, never thrown away
        let mut saved_local = false;
        if let Some(loc) = app.game.take() {
            app.local_saved = Some(loc);
            saved_local = true;
        }
        app.net.net_active = true;
        app.net.screen = NetScreen::Off;
        // tell the player where their local game went (passive notice)
        app.net.popup = if saved_local { Some(NetPopup::Started) } else { None };
        app.game = Some(g);
        app.anim = None;
        note_toss(app);
        app.focus = 0.0;
        app.opt_open = false;
        app.mort_menu = false; app.build_menu = false;
        trade_clear(app);
        app.cam_azim = 20.0;
        app.cam_elev = 42.0;
        app.cam_dist = 15.0;
    } else {
        app.net.status = "WAITING FOR GAME STATE...".into();
        app.net.status_err = false;
    }
}

/// Connect to the server in browse mode: ask for its game list.
pub fn net_connect(app: &mut App) {
    let n = &mut app.net;
    if n.connecting { return; }
    let addr_txt = n.addr.trim().to_string();
    if addr_txt.is_empty() {
        n.status = "ENTER A SERVER ADDRESS FIRST".into();
        n.status_err = true;
        return;
    }
    let (host, port_from_addr) = match parse_server_addr(&addr_txt) {
        Some(x) => x,
        None => {
            n.status = "THAT ADDRESS DOES NOT LOOK RIGHT".into();
            n.status_err = true;
            return;
        }
    };
    let port: u16 = match port_from_addr.or_else(|| n.port.trim().parse::<u16>().ok()) {
        Some(p) => p,
        None => {
            n.status = "PORT MUST BE 1-65535".into();
            n.status_err = true;
            return;
        }
    };
    n.client = None;
    n.connected = false;
    n.games.clear();
    n.disc_expected = false;
    match NetClient::spawn(&host, port, FirstCmd::Browse) {
        Ok(c) => {
            n.client = Some(c);
            n.connecting = true;
            n.status_err = false;
            n.status = format!("CONNECTING TO {}:{} ...", host, port);
        }
        Err(e) => {
            n.status_err = true;
            n.status = format!("COULD NOT START NETWORK: {}", e);
        }
    }
}

pub fn net_player_name(app: &App) -> String {
    net_player_name_of(&app.net)
}

pub fn net_player_name_of(n: &NetState) -> String {
    let mut name = n.name.trim().to_string();
    if name.is_empty() { name = default_name(); }
    name
}

pub fn net_host_game(app: &mut App) {
    let n = &mut app.net;
    if n.client.is_none() || !n.connected {
        n.status = "CONNECT TO A SERVER FIRST".into();
        n.status_err = true;
        return;
    }
    let game = n.game.trim().to_string();
    if game.is_empty() {
        n.status = "ENTER A GAME NAME FIRST".into();
        n.status_err = true;
        return;
    }
    let name = net_player_name_of(n);
    n.status = format!("HOSTING '{}' ...", game);
    n.status_err = false;
    if let Some(c) = n.client.as_ref() {
        c.send(NetCmd::HostGame { name, game });
        // the room should open with the player count chosen in the menu,
        // not the server default of 2 (messages stay in send order)
        c.send(NetCmd::Players(app.count));
    }
}

pub fn net_join_game(app: &mut App) {
    let n = &mut app.net;
    if n.client.is_none() || !n.connected {
        n.status = "CONNECT TO A SERVER FIRST".into();
        n.status_err = true;
        return;
    }
    let game = n.game.trim().to_string();
    if game.is_empty() {
        n.status = "CLICK A GAME IN THE LIST (OR TYPE ITS NAME)".into();
        n.status_err = true;
        return;
    }
    let name = net_player_name_of(n);
    n.status = format!("JOINING '{}' ...", game);
    n.status_err = false;
    if let Some(c) = n.client.as_ref() { c.send(NetCmd::JoinGame { game, name }); }
}

/// Auto-join the moment the server has started the game. A running local
/// game is paused and saved on the way in (net_enter_game does that).
pub fn net_try_autostart(app: &mut App) {
    let enter = {
        let n = &app.net;
        n.started && !n.net_active && n.pending_state.is_some()
    };
    if !enter {
        return;
    }
    net_enter_game(app);
}

pub fn net_disconnect(app: &mut App) {
    let n = &mut app.net;
    n.disc_expected = true;
    if let Some(c) = n.client.take() {
        c.send(NetCmd::Disconnect);
    }
    let was_net = n.net_active;
    n.net_active = false;
    n.started = false;
    n.connecting = false;
    n.connected = false;
    n.games.clear();
    n.popup = None;
    n.screen = NetScreen::Off;
    n.room.clear();
    n.host = false;
    n.host_seat = 0;
    n.lobby.clear();
    n.prev_lobby.clear();
    n.known_seats = 0;
    n.ready.clear();
    n.pending_state = None;
    n.status = "DISCONNECTED".into();
    n.status_err = false;
    if was_net {
        app.game = None;
        app.anim = None;
        app.focus = 0.0;
    }
    // a paused local game can come back
    if app.local_saved.is_some() {
        n.popup = Some(NetPopup::ResumeSaved);
    }
}

pub fn net_event(app: &mut App, ev: NetEvent) {
    let n = &mut app.net;
    // set inside the match, acted on after the borrow of app.net ends
    let mut want_autostart = false;
    match ev {
        NetEvent::Connected => {
            n.connecting = true;
            if let Some(c) = n.client.as_ref() { c.send(NetCmd::List); }
            n.status = "CONNECTED - LOADING GAME LIST...".into();
            n.status_err = false;
        }
        NetEvent::ConnectFailed(m) => {
            n.connecting = false;
            n.status_err = true;
            n.status = format!("CONNECTION FAILED: {}", m);
            if let Some(g) = app.game.as_mut() { g.log(format!("NETWORK: {}", m)); }
        }
        NetEvent::Rooms(games) => {
            n.connected = true;
            n.connecting = false;
            n.games = games;
            if n.screen == NetScreen::Menu && n.status_err {
                n.status = format!("{} GAME(S) ON THIS SERVER - CLICK ONE TO JOIN", n.games.len());
                n.status_err = false;
            }
        }
        NetEvent::Welcome { room, seat, host, .. } => {
            // a client that is already seated must NEVER adopt a second
            // welcome - that was the "waiting for player 1" bug: the host
            // used to receive the joiner's welcome and took over their seat
            if !n.room.is_empty() {
                return;
            }
            n.connecting = false;
            n.room = room;
            n.seat = seat;
            n.host = host;
            n.known_seats = 1;
            n.ready.clear();
            n.screen = NetScreen::Panel;
            n.popup = None;
            n.status_err = false;
            n.status = if host {
                format!("YOU HOST '{}' - OTHERS CAN CLICK IT IN THE LIST", n.room)
            } else {
                format!("JOINED '{}' AS SEAT {}", n.room, seat + 1)
            };
        }
        NetEvent::Lobby { seats, ready, started, host, max_players, rules } => {
            n.prev_lobby = std::mem::replace(&mut n.lobby, seats.clone());
            n.ready = ready;
            n.host_seat = host;
            n.max_players = max_players;
            n.rules = rules;
            let humans = seats.iter().filter(|s| s.is_some()).count();
            let new_names: Vec<String> = seats.iter().enumerate()
                .filter(|(i, s)| s.is_some() && n.prev_lobby.get(*i).map_or(true, |p| p.is_none()))
                .map(|(_, s)| s.clone().unwrap_or_default())
                .collect();
            if started {
                n.started = true;
                if !n.net_active {
                    // enter automatically; a running local game is saved
                    want_autostart = true;
                }
            } else {
                n.started = false;
                if n.net_active {
                    // host restarted: leave the network game, back to lobby
                    n.net_active = false;
                    app.game = None;
                    app.anim = None;
                    app.focus = 0.0;
                    n.screen = NetScreen::Panel;
                    n.popup = None;
                    n.status = "BACK IN THE LOBBY".into();
                    n.status_err = false;
                } else if humans > n.known_seats && n.screen != NetScreen::Panel && n.popup.is_none() {
                    let msg = if new_names.is_empty() {
                        format!("{} PLAYERS ARE IN THE LOBBY", humans)
                    } else {
                        format!("{} JOINED THE LOBBY", new_names.join(" + "))
                    };
                    n.popup = Some(NetPopup::Joined(msg));
                }
            }
            n.known_seats = humans;
        }
        NetEvent::State(g) => {
            if n.net_active {
                // announce players that dropped out of this running game
                let mut left: Vec<String> = Vec::new();
                if let Some(old) = app.game.as_ref() {
                    for (i, np) in g.players.iter().enumerate() {
                        if np.gone && old.players.get(i).map(|p| !p.gone).unwrap_or(false) {
                            left.push(np.name.clone());
                        }
                    }
                }
                let before = app.game.as_ref().map(snap_positions);
                app.game = Some(*g);
                if let (Some(gg), Some(b)) = (app.game.as_ref(), before) {
                    if let Some(a) = make_anim(gg, &b) {
                        app.anim = Some(a);
                    }
                }
                // announce the drop-out before the whole-app borrow below
                if !left.is_empty() && n.popup.is_none() {
                    if let Some(gg) = app.game.as_mut() {
                        gg.log("A PLAYER LEFT THE GAME".to_string());
                    }
                    n.popup = Some(NetPopup::Left(format!("{} LEFT THE GAME", left.join(" + "))));
                }
                // a fresh game arriving over the wire: show its opening toss
                note_toss(&mut *app);
            } else {
                n.pending_state = Some(*g);
                // if the game already started, step straight in
                want_autostart = true;
            }
        }
        NetEvent::Ended(m) => {
            // too few players left: the room's game is over. Leave it right
            // away with the reason as a passive notice; the room survives in
            // the lobby for a new game.
            n.popup = Some(NetPopup::Ended(m));
            n.started = false;
            if n.net_active {
                n.net_active = false;
                n.screen = NetScreen::Panel;
                app.game = None;
                app.anim = None;
                app.focus = 0.0;
                app.last_move = None;
                trade_clear(app);
            }
        }
        NetEvent::Err(m) => {
            n.status_err = true;
            n.status = format!("SERVER: {}", m);
            if let Some(g) = app.game.as_mut() { g.log(format!("SERVER: {}", m)); }
            // a rejected offer must not leave the client stuck "waiting"
            if app.trade.await_resp {
                app.trade.await_resp = false;
            }
        }
        NetEvent::Chat(name, msg) => {
            n.chat.push((name, msg));
            if n.chat.len() > 40 {
                let k = n.chat.len() - 40;
                n.chat.drain(..k);
            }
        }
        NetEvent::TradeOffer { from, give, get, cash_out, cash_in } => {
            // an offer for us: show it as a popup. If another popup is up,
            // hold it back until that one is gone (the server only ever
            // holds one pending offer at a time, so one slot is enough).
            let from_name = app.game.as_ref()
                .and_then(|g| g.players.get(from).map(|p| p.name.clone()))
                .unwrap_or_else(|| format!("PLAYER {}", from + 1));
            let (gives, wants) = (
                offer_summary(&give, cash_out),
                offer_summary(&get, cash_in),
            );
            let popup = NetPopup::TradeOffer {
                seat: from,
                l1: format!("{} OFFERS YOU A TRADE", from_name),
                l2: format!("THEY GIVE:  {}", gives),
                l3: format!("THEY WANT: {}", wants),
            };
            if n.popup.is_none() {
                n.popup = Some(popup);
            } else {
                n.offer_wait = Some(popup);
            }
        }
        NetEvent::TradeResult { ok, m, from } => {
            let _ = ok;
            // our own offer got an answer (or the server cleared it): stop
            // waiting - the outcome itself is in the game log via State
            if app.trade.await_resp && from == n.seat {
                app.trade.await_resp = false;
            }
            // the proposer withdrew or left: close a matching offer popup
            let close = matches!(&n.popup, Some(NetPopup::TradeOffer { seat, .. }) if *seat == from);
            if close {
                n.popup = None;
            }
            if m == "PLAYER LEFT" || m == "WITHDRAWN" {
                if let Some(g) = app.game.as_mut() {
                    g.log(format!("TRADE OFFER ENDED: {}", m));
                }
            }
        }
        NetEvent::Disconnected => {
            if n.disc_expected {
                n.disc_expected = false;
                return;
            }
            n.client = None;
            n.connecting = false;
            n.connected = false;
            n.games.clear();
            // full session reset: a stale room would make the client ignore
            // the welcome of its NEXT game
            n.room.clear();
            n.seat = 0;
            n.host = false;
            n.host_seat = 0;
            n.known_seats = 0;
            n.ready.clear();
            n.lobby.clear();
            n.prev_lobby.clear();
            let was_net = n.net_active;
            n.net_active = false;
            n.started = false;
            if was_net {
                app.game = None;
                app.anim = None;
                app.focus = 0.0;
            }
            n.screen = NetScreen::Menu;
            n.status_err = true;
            n.status = "CONNECTION LOST".into();
            if let Some(g) = app.game.as_mut() { g.log("NETWORK: CONNECTION LOST".to_string()); }
        }
    }
    // act on auto-start now that the borrow of app.net has ended
    if want_autostart {
        if app.net.started && !app.net.net_active && app.net.pending_state.is_none() {
            app.net.status = "GAME STARTING...".into();
            app.net.status_err = false;
        }
        net_try_autostart(app);
    }
}

pub fn net_poll(app: &mut App) {
    let evs: Vec<NetEvent> = match app.net.client.as_ref() {
        Some(c) => c.recv_all(),
        None => Vec::new(),
    };
    for ev in evs {
        net_event(app, ev);
    }
    // a held-back trade offer pops up as soon as no other popup is up
    if app.net.popup.is_none() {
        if let Some(p) = app.net.offer_wait.take() {
            app.net.popup = Some(p);
        }
    }
    // a parked local game stays findable: on the main menu, re-offer the
    // resume popup (at most once per 25 s) until the player takes it back
    if app.local_saved.is_some() && app.game.is_none() && app.net.popup.is_none()
        && app.net.screen == NetScreen::Off && app.time - app.resume_prompt_t > 25.0
    {
        app.net.popup = Some(NetPopup::ResumeSaved);
        app.resume_prompt_t = app.time;
    }
    // keepalive so NATs/firewalls don't drop the connection
    if app.net.client.is_some() && app.time - app.net.last_ping > 5.0 {
        app.net.last_ping = app.time;
        net_send(app, NetCmd::Ping);
    }
    // keep the hosted-games list fresh while the network menu is open
    if app.net.client.is_some() && app.net.screen == NetScreen::Menu && app.time - app.net.last_list > 2.0 {
        app.net.last_list = app.time;
        net_send(app, NetCmd::List);
    }
}

pub fn prompt_for(g: &Game, my_turn: bool) -> String {
    if g.phase == Phase::GameOver {
        return String::new();
    }
    let human = !g.cur().is_ai();
    match g.phase {
        Phase::Auction => {
            let t = g.auction.as_ref().map(|a| a.turn).unwrap_or(g.current);
            format!("AUCTION - {} IS BIDDING...", g.players[t].name)
        }
        Phase::Buy => {
            if !human { "COMPUTER IS DECIDING...".to_string() }
            else if my_turn { "CHOOSE BUY OR PASS".to_string() }
            else { format!("{} IS DECIDING TO BUY...", g.cur().name) }
        }
        Phase::Roll => {
            if g.awaiting_end {
                if !human { "COMPUTER IS DECIDING...".to_string() }
                else if my_turn { "YOUR MOVE: TRADE / MORTGAGE / BUILD - THEN END TURN [E]".to_string() }
                else { format!("{} WRAPS UP THEIR TURN...", g.cur().name) }
            } else if g.cur().in_jail {
                if human {
                    if my_turn {
                        if g.has_jail_options() {
                            "IN JAIL:  J  PAY/USE CARD   OR   SPACE  ROLL FOR DOUBLES".to_string()
                        } else {
                            "IN JAIL:  SPACE  TO ROLL FOR DOUBLES".to_string()
                        }
                    } else { format!("{} IS IN JAIL...", g.cur().name) }
                } else { "COMPUTER IS IN JAIL...".to_string() }
            } else if human {
                if my_turn { "PRESS  SPACE  TO ROLL THE DICE".to_string() }
                else { format!("WAITING FOR {}...", g.cur().name) }
            } else {
                "COMPUTER IS THINKING...".to_string()
            }
        }
        _ => String::new(),
    }
}

/// Cycle through buildable spots; shared by local play and network intents.
pub fn build_pick(g: &Game, cycle: &mut usize) -> Option<usize> {
    let p = g.current;
    let mut spots: Vec<usize> = (0..40).filter(|&i| g.can_build(p, i)).collect();
    if spots.is_empty() { return None; }
    spots.sort_by_key(|&i| (g.houses[i], i));
    let pick = spots[*cycle % spots.len()];
    *cycle += 1;
    Some(pick)
}

pub fn human_build(app: &mut App) {
    if let Some(g) = app.game.as_mut() {
        let p = g.current;
        match build_pick(g, &mut app.build_cycle) {
            None => g.log("NOTHING TO BUILD (NEED A COMPLETE COLOR GROUP)".to_string()),
            Some(pick) => {
                let cost = BOARD[pick].house_cost;
                if g.players[p].cash < cost {
                    g.log(format!("NOT ENOUGH CASH TO BUILD ($/{}/{})", g.players[p].cash, cost));
                } else {
                    g.build_house(p, pick);
                }
            }
        }
    }
}

