//! Shared application state machine: menus, local + network play,
//! trade/build/mortgage menus, rules, shoutbox. Platform shells
//! (desktop window, browser canvas) feed input and render output;
//! all game-agnostic logic lives here so both behave identically.

use crate::game::{BOARD, FreeParkingRule, Game, Kind, Language, Phase, Rules};
use crate::netmap::{net_spawn, parse_server_addr, FirstCmd, NetBackend, NetCmd, NetEvent};
use crate::protocol::{DirServer, GameInfo};
use crate::render;
use crate::render::{Camera, Scene};
use crate::scene;
use crate::ui;
use crate::ui::IHit;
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

/// The seat the trade / mortgage / build menus act for: during Phase::Debt
/// that is the debtor (they are the one raising the money), otherwise the
/// current player. A debt can open against a player who is NOT the current
/// one (a "collect from each player" card), and the official rules let that
/// player mortgage, sell and trade to resolve it - the menus follow them.
/// In a network game the debtor only when it is this client's seat; in a
/// local game a human debtor (hotseat: the keyboard resolves them). AI
/// debtors are driven by the AI policy, never by the menus.
/// True when the menu actor is this client: in a network game the actor
/// must be our own seat; locally any human turn or our own debt counts.
fn actor_is_me(app: &App) -> bool {
    let Some(g) = app.game.as_ref() else { return false };
    let actor = menu_actor(app);
    if app.net.net_active {
        actor == app.net.seat
    } else {
        g.phase != crate::game::Phase::GameOver && !g.cur().is_ai()
    }
}

pub fn menu_actor(app: &App) -> usize {
    let Some(g) = app.game.as_ref() else { return 0 };
    if g.phase == Phase::Debt {
        if let Some(d) = &g.debt {
            let actionable = if app.net.net_active {
                d.p == app.net.seat
            } else {
                g.players[d.p].kind == Kind::Human
            };
            if actionable { return d.p; }
        }
    }
    g.current
}

/// Declare bankruptcy for the local debtor: in a network game the server
/// validates and applies it; locally the engine does it right here.
fn local_declare_bankruptcy(app: &mut App) {
    if app.net.net_active {
        net_send(app, NetCmd::Act { a: "bankrupt".into(), space: None });
    } else if let Some(g) = app.game.as_mut() {
        if let Some(p) = g.debt.as_ref().map(|d| d.p) {
            g.declare_bankruptcy();
            g.resume_after_bankrupt(p);
        }
    }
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
    /// While Some(pos): the user is dragging the board to orbit/tilt the
    /// camera; pos is the previous frame's pointer position (delta source).
    pub cam_drag: Option<(i64, i64)>,
    pub focus: f32,
    pub last_move: Option<(usize, f32, f32)>,
    pub ai_timer: f32,
    pub time: f32,
    pub build_cycle: usize,

    pub mort_menu: bool,
    pub build_menu: bool,
    /// first visible row in the build menu list (list scrolls when > 6 groups)
    pub bld_scroll: usize,
    pub mort_sel: usize,
    pub opt_open: bool,
    /// House rules for LOCAL games (set via the RULES button / menu).
    /// Network games take their rules from the server room instead.
    pub rules: Rules,
    /// House-rules menu open (local start menu or net lobby).
    pub rules_menu: bool,
    pub trade: TradeState,
    /// title-deed popup (space, app.time it expires) shown for one second
    /// when the current player lands on an unowned buyable space
    pub deed_pop: Option<(usize, f32)>,
    /// When Some(player), the deeds panel shows that player's deeds instead
    /// of the current player's. Set by clicking a player card in the panel.
    pub deed_view: Option<usize>,
    /// When Some(space), a large deed popup is shown on the left side of
    /// the screen. Toggled by clicking a deed card in the panel, or by
    /// clicking the popup itself to dismiss it.
    pub deed_inspect: Option<usize>,
    /// previous position of the current player, to detect landings
    pub last_seen_pos: Option<usize>,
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
    pub give_jail: u32,     // Get Out of Jail Free cards you offer
    pub get_jail: u32,      // Get Out of Jail Free cards you request
    pub give_scroll: usize, // first visible row of the "you give" column
    pub get_scroll: usize,  // first visible row of the "you get" column
}

impl TradeState {
    pub fn fresh() -> TradeState {
        TradeState { open: false, await_resp: false, target: 0, give: Vec::new(), get: Vec::new(),
                     cash_out: 0, cash_in: 0, give_jail: 0, get_jail: 0,
                     give_scroll: 0, get_scroll: 0 }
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
    app.trade.give_jail = 0;
    app.trade.get_jail = 0;
    app.trade.give_scroll = 0;
    app.trade.get_scroll = 0;
    if let Some(g) = app.game.as_ref() {
        let n = g.players.len();
        let base = menu_actor(app);
        let mut t = base;
        for k in 1..=n {
            let i = (base + k) % n;
            if g.players[i].alive { t = i; break; }
        }
        app.trade.target = t;
    }
}

pub fn trade_cycle_target(app: &mut App, dir: i32) {
    if let Some(g) = app.game.as_ref() {
        let n = g.players.len();
        let cur = menu_actor(app);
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
    app.trade.give_scroll = 0;
    app.trade.get_scroll = 0;
}

/// +/− stepper of the trade menu's Get Out of Jail Free card rows.
/// Clamped to the number of cards that side actually holds.
pub fn trade_toggle_jail(app: &mut App, side: usize, dir: i32) {
    let (cur, max) = {
        let g = app.game.as_ref().unwrap();
        let t = if side == 0 { menu_actor(app) } else { app.trade.target.min(g.players.len() - 1) };
        let cur = if side == 0 { app.trade.give_jail } else { app.trade.get_jail };
        (cur as i64, g.jail_cards(t) as i64)
    };
    let nv = (cur + dir as i64).clamp(0, max) as u32;
    if side == 0 { app.trade.give_jail = nv; } else { app.trade.get_jail = nv; }
}

/// Open the trade menu (T key or options). In a network game the first
/// offer must never be aimed at yourself, so the target is advanced.
pub fn open_trade_menu(app: &mut App) {
    app.trade.open = true;
    app.opt_open = false;
    app.mort_menu = false; app.build_menu = false;
    trade_reset(app);
    if app.net.net_active {
        if let Some(_g) = app.game.as_ref() {
            if app.trade.target == menu_actor(app) {
                trade_cycle_target(app, 1);
            }
        }
    }
}

/// Compact "properties + cash (+ jail cards)" summary for trade popups.
pub fn offer_summary(spaces: &[usize], cash: u32, jail: u32) -> String {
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
    }
    if jail > 0 {
        if !s.is_empty() { s.push_str(" + "); }
        s.push_str(&format!("{} JAIL CARD{}", jail, if jail > 1 { "S" } else { "" }));
    }
    if s.is_empty() {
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
        (menu_actor(app), app.trade.target.min(g.players.len() - 1))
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
            give_jail: app.trade.give_jail,
            get_jail: app.trade.get_jail,
        });
        trade_clear(app);
        app.trade.await_resp = true;
        return;
    }
    let err = {
        let g = app.game.as_ref().unwrap();
        g.trade_error(from, to, &app.trade.give, &app.trade.get, app.trade.cash_out, app.trade.cash_in,
            app.trade.give_jail, app.trade.get_jail)
    };
    if let Some(e) = err {
        app.game.as_mut().unwrap().log(format!("TRADE: {}", e));
        return;
    }
    let target_ai = app.game.as_ref().unwrap().players[to].is_ai();
    if target_ai {
        let accept = {
            let g = app.game.as_ref().unwrap();
            g.ai_trade_accepts(to, from, &app.trade.give, &app.trade.get, app.trade.cash_out, app.trade.cash_in,
                app.trade.give_jail, app.trade.get_jail)
        };
        let g = app.game.as_mut().unwrap();
        if accept {
            g.exec_trade(from, to, &app.trade.give, &app.trade.get, app.trade.cash_out, app.trade.cash_in,
                app.trade.give_jail, app.trade.get_jail);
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
        (menu_actor(app), app.trade.target.min(g.players.len() - 1))
    };
    let g = app.game.as_mut().unwrap();
    if accept {
        g.exec_trade(from, to, &app.trade.give, &app.trade.get, app.trade.cash_out, app.trade.cash_in,
            app.trade.give_jail, app.trade.get_jail);
    } else {
        g.log(format!("{} DECLINES THE TRADE.", g.players[to].name));
    }
    trade_clear(app);
}

// ================= network client state =================

#[derive(Clone, Copy, PartialEq)]
pub enum NetScreen { Off, Menu, Panel }

/// This server's own directory/host status, as reported by the connected
/// server (loopback connections only - C2S::ServerInfo -> S2C::ServerInfo).
#[derive(Clone, Default)]
pub struct SrvInfoView {
    pub advertising: bool,
    /// stored external (internet-facing) address, split for editing
    pub external_ip: String,
    pub external_port: u16,
    /// this machine's LAN address, shown as the port-forwarding hint
    pub lan_ip: String,
    pub status: String,
    pub has_key: bool,
}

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
    /// "host:port" of the LAST connect attempt - shown when it fails so the
    /// player can see exactly what was tried
    pub tried: String,
    pub focus: Option<usize>,
    pub max_players: usize,
    /// House rules in force for the hosted/joined room (server-authoritative).
    pub rules: Rules,
    // connection
    pub client: Option<Box<dyn NetBackend>>,
    pub connecting: bool,
    pub connected: bool,
    pub games: Vec<GameInfo>,
    /// PUBLIC SERVERS directory: ping-verified live servers, relayed by the
    /// connected server (browsers cannot reach the directory API directly).
    pub dir_servers: Vec<DirServer>,
    /// Status line explaining the directory state ("LIVE", "STALE - ...",).
    pub dir_status: String,
    /// This server's directory/host status (loopback connections only);
    /// powers the SERVER menu with the advertising toggle.
    pub srv_info: Option<SrvInfoView>,
    /// PUBLIC SERVERS directory overlay open? (network menu only)
    pub dir_menu: bool,
    /// SERVER (host settings) overlay open? Loopback connections only.
    pub srv_menu: bool,
    /// SERVER overlay: external-address fields being edited (filled from the
    /// server's ServerInfo reply), the focused field (0=ip, 1=port), the
    /// publish-confirmation dialog and an error line shown INSIDE the
    /// overlay - the network status line behind it is dimmed and used to be
    /// overwritten by room-list refreshes within a second (the "swiftly
    /// appearing" error players could never read).
    pub srv_ip: String,
    pub srv_port: String,
    pub srv_focus: Option<usize>,
    pub srv_confirm: bool,
    pub srv_err: String,
    /// SERVER overlay: note line under the address fields (e.g. "DETECTED
    /// VIA API.IPIFY.ORG - PRESS SAVE TO KEEP"); cleared by a ServerInfo
    /// reply or when the host starts typing.
    pub srv_note: String,
    /// SERVER overlay: an external-IP detection is in flight (button dim).
    pub srv_detecting: bool,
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
            tried: String::new(),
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
            dir_servers: Vec::new(),
            dir_status: String::new(),
            srv_info: None,
            dir_menu: false,
            srv_menu: false,
            srv_ip: String::new(),
            srv_port: String::new(),
            srv_focus: None,
            srv_confirm: false,
            srv_err: String::new(),
            srv_note: String::new(),
            srv_detecting: false,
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
        trade: false, trade_await: false, trade_rows: 0, debt_banner: false,
        net_popup: false, net_panel: panel, rules_menu: true, auc: false,
        roll_pill: false, roll_text: String::new(),
        deed_rects: Vec::new(), player_cards: Vec::new(), inspect_rect: None,
        inspect_actions: false,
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
        app.cam_drag = None;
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
        app.cam_drag = None;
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
    n.tried = format!("{}:{}", host, port);
    n.client = None;
    n.connected = false;
    n.games.clear();
    n.disc_expected = false;
    match net_spawn(&host, port, FirstCmd::Browse) {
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
        // ...and with the house rules the host picked via the settings
        // menu's RULES button: the server stores them per hosted game and
        // broadcasts them to everyone who joins (host-only afterwards)
        c.send(NetCmd::SetRules(app.rules.clone()));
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

/// Is the address field pointing at this machine? The SERVER overlay (host
/// settings) is only offered for loopback connections - and the server
/// refuses the admin messages from anywhere else anyway (belt and braces).
fn addr_is_loopback(app: &App) -> bool {
    match parse_server_addr(&app.net.addr) {
        Some((host, _)) => {
            // case-insensitive: "LOCALHOST" typed by hand is still loopback
            let h = host.to_ascii_lowercase();
            matches!(h.as_str(), "localhost" | "127.0.0.1" | "::1" | "[::1]")
        }
        None => false,
    }
}

/// Input limits for the SERVER overlay's address fields: 0 = external IP
/// (printable ASCII, no spaces - the server does the strict check),
/// 1 = port (digits only).
fn srv_field_limit(f: usize) -> usize {
    match f {
        0 => 64,
        _ => 5,
    }
}

fn srv_field_ok(f: usize, c: char) -> bool {
    match f {
        0 => c.is_ascii_graphic() && c != ' ',
        _ => c.is_ascii_digit(),
    }
}

/// Send the SERVER overlay's address fields to the server. The port travels
/// as text so the server produces the single validation error; both the SAVE
/// button and Enter in a field land here.
fn srv_save_external(app: &mut App) {
    let ip = app.net.srv_ip.trim().to_string();
    let port = app.net.srv_port.trim().to_string();
    app.net.srv_focus = None;
    net_send(app, NetCmd::SetExternal { ip, port });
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
            n.status = if n.tried.is_empty() {
                format!("CONNECTION FAILED: {}", m)
            } else {
                format!("CONNECTION FAILED: {} - IS A SERVER RUNNING ON {}?", m, n.tried)
            };
            // a socket that never came up is dead: drop it so the NETWORK
            // button reopens the settings menu (not an empty lobby panel)
            // and the keepalive pings stop piling up in its send buffer
            if !n.connected && n.room.is_empty() {
                n.client = None;
            }
            if let Some(g) = app.game.as_mut() { g.log(format!("NETWORK: {}", m)); }
        }
        NetEvent::Directory(servers, status) => {
            n.dir_servers = servers;
            n.dir_status = status;
        }
        NetEvent::ServerInfo { advertising, external_ip, external_port, lan_ip, status, has_key } => {
            // the reply is authoritative: refill the editable fields with
            // what the server actually stored (also normalises typos)
            n.srv_err.clear();
            n.srv_note.clear();
            n.srv_detecting = false;
            n.srv_ip = external_ip.clone();
            n.srv_port = if external_port >= 1 { external_port.to_string() } else { String::new() };
            n.srv_info = Some(SrvInfoView { advertising, external_ip, external_port, lan_ip, status, has_key });
        }
        NetEvent::IpDetected { ip, via } => {
            // prefill the field - the host still presses SAVE to keep it
            n.srv_detecting = false;
            n.srv_ip = ip;
            n.srv_note = format!("DETECTED VIA {} - PRESS SAVE TO KEEP", via);
        }
        NetEvent::Rooms(games) => {
            n.connected = true;
            n.connecting = false;
            n.games = games;
            // the first list after connecting doubles as the "you are in"
            // confirmation; later refreshes keep the count in sync too.
            // A red error is NEVER overwritten by a refresh: it stays until
            // the player acts on it (the old code replaced it within a
            // second, so error messages seemed to appear and vanish).
            if n.screen == NetScreen::Menu
                && !n.status_err
                && (n.connecting || n.status.starts_with("CONNECTING")
                    || n.status.starts_with("CONNECTED"))
            {
                n.status = format!("CONNECTED - {} GAME(S) ONLINE - CLICK HOST GAME OR PICK ONE", n.games.len());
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
            if n.srv_menu {
                // keep the reason visible INSIDE the SERVER overlay too -
                // the status line behind it is dimmed and easy to miss
                n.srv_err = m.clone();
            }
            // a failed detection must not leave the DETECT button dimmed
            n.srv_detecting = false;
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
        NetEvent::TradeOffer { from, give, get, cash_out, cash_in, give_jail, get_jail } => {
            // an offer for us: show it as a popup. If another popup is up,
            // hold it back until that one is gone (the server only ever
            // holds one pending offer at a time, so one slot is enough).
            let from_name = app.game.as_ref()
                .and_then(|g| g.players.get(from).map(|p| p.name.clone()))
                .unwrap_or_else(|| format!("PLAYER {}", from + 1));
            let (gives, wants) = (
                offer_summary(&give, cash_out, give_jail),
                offer_summary(&get, cash_in, get_jail),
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

/// Whether the top prompt pill is currently a click-to-roll button, plus the
/// exact text it shows (so the hit rect matches the painted pill). Computed
/// once per frame and shared by the hit-test context and the click handler.
struct RollPrompt {
    is_roll: bool,
    text: String,
}

/// Single source of truth for "is the prompt pill a roll button right now?".
/// Both the click handler and the hover/hit context call this, so they can
/// never disagree about when a click on the pill counts as a roll.
fn roll_prompt_state(app: &App, anim_active: bool, buy_showing: bool) -> RollPrompt {
    let g = match app.game.as_ref() { Some(g) => g, None => {
        return RollPrompt { is_roll: false, text: String::new() };
    } };
    let my_turn = !app.net.net_active || g.current == app.net.seat;
    let pill_hidden = anim_active || buy_showing || app.trade.open
        || app.net.popup.is_some() || app.opt_open || app.mort_menu
        || app.build_menu || app.rules_menu || g.phase == Phase::GameOver;
    let is_roll = my_turn && !pill_hidden && g.phase == Phase::Roll
        && !g.awaiting_end && !g.cur().is_ai();
    RollPrompt { is_roll, text: prompt_for(g, my_turn) }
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


/// Platform-neutral key set: everything the input layer reacts to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    Left, Right, Up, Down, Enter, Escape, Backspace, Tab, Space,
    Ctrl, Equal, Minus,
    A, B, C, E, H, J, K, M, N, P, T, U, V, X, Y,
    Key1, Key2, Key3, Key4,
}

/// One frame worth of platform events, translated.
pub struct Input {
    /// characters typed since the last frame
    pub chars: Vec<char>,
    /// keys pressed since the last frame (auto-repeat suppressed)
    pub pressed: Vec<Key>,
    /// keys held during this frame
    pub held: Vec<Key>,
    /// mouse in framebuffer pixels, None when outside
    pub mouse: Option<(i64, i64)>,
    /// a left click happened since the last frame
    pub clicked: bool,
    /// the left button is held down this frame (board-drag orbiting)
    pub mouse_down: bool,
    /// Ctrl+V payload from the platform clipboard, consumed once
    pub paste: Option<String>,
}

impl Input {
    pub fn pressed_key(&self, k: Key) -> bool { self.pressed.contains(&k) }
    pub fn held_key(&self, k: Key) -> bool { self.held.contains(&k) }
}

pub const LANG_ORDER: [Language; 4] = [Language::English, Language::Dutch, Language::British, Language::German];

impl App {
    /// Fresh state exactly as the desktop shell boots it: start menu,
    /// 2-player default, orbiting preview board. Both shells build their
    /// App through this so browser and desktop behave identically from
    /// frame one.
    pub fn fresh() -> App {
        App {
            count: 2,
            kinds: [Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai],
            sel: 0,
            lang: Language::default(),
            game: None,
            preview: Game::new([Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 4, 97531),
            cam_azim: 20.0,
            cam_elev: 42.0,
            cam_dist: 15.0,
            cam_auto: true,
            cam_drag: None,
            focus: 0.0,
            last_move: None,
            ai_timer: 1.0,
            time: 0.0,
            build_cycle: 0,
            mort_menu: false,
            build_menu: false,
            bld_scroll: 0,
            mort_sel: 0,
            rules: Rules::default(),
            rules_menu: false,
            opt_open: false,
            trade: TradeState::fresh(),
            deed_pop: None,
            deed_view: None,
            deed_inspect: None,
            last_seen_pos: None,
            net: NetState::fresh(),
            local_saved: None,
            resume_prompt_t: 0.0,
            keyq: KeyChars::default(),
            anim: None,
            buy_wait: 0.0,
            toss_note: String::new(),
            toss_t: 0.0,
            quit: false,
        }
    }
}

/// Shoutbox typing: drains pending characters, backspace / enter.
pub fn chat_type(app: &mut App, inp: &mut Input) {
    let chars: Vec<char> = std::mem::take(&mut inp.chars);
    for c in chars {
        if (c.is_ascii_graphic() || c == ' ') && app.net.chat_input.chars().count() < 96 {
            app.net.chat_input.push(c);
        }
    }
    if inp.pressed_key(Key::Backspace) {
        app.net.chat_input.pop();
    }
    if inp.pressed_key(Key::Enter) {
        let msg = app.net.chat_input.trim().to_string();
        if !msg.is_empty() {
            if app.net.room.is_empty() && app.net.name.trim().is_empty() {
                // no name, no chat: browsing players need a name set
                app.net.chat_input.clear();
            } else {
                let name = if app.net.room.is_empty() { app.net.name.trim().to_string() } else { String::new() };
                net_send(app, NetCmd::Say { msg, name });
                app.net.chat_input.clear();
            }
        }
    }
}

pub fn frame(app: &mut App, dt: f32, inp: &mut Input, fb: &mut [u32], zbuf: &mut [f32], scene: &mut Scene) {
    let mut paste = inp.paste.take();
        app.time += dt;

        // ---------------- network events ----------------
        net_poll(app);

        // ---------------- walk animation ----------------
        let mut moving: Option<(usize, f32, f32, f32)> = None;
        if let Some(a) = app.anim.as_mut() {
            a.t += dt;
            let total = a.step_dur * (a.path.len() - 1) as f32;
            if a.t >= total {
                app.anim = None;
            } else {
                let f = a.t / a.step_dur;
                let k = (f.floor() as usize).min(a.path.len() - 2);
                let frac = (f - k as f32).clamp(0.0, 1.0);
                let (x0, z0) = scene::token_anchor(a.pi, a.path[k]);
                let (x1, z1) = scene::token_anchor(a.pi, a.path[k + 1]);
                let x = x0 + (x1 - x0) * frac;
                let z = z0 + (z1 - z0) * frac;
                let hop = (frac * std::f32::consts::PI).sin() * 0.26;
                moving = Some((a.pi, x, z, hop));
            }
        }
        let anim_active = app.anim.is_some();
        // buy-card timing: count the settle time only once the pawn has
        // fully landed on a property that is actually for sale
        let buy_pending = app.game.as_ref().map_or(false, |g| {
            g.phase == Phase::Buy && g.buy_space.is_some() && !g.cur().is_ai()
                && (!app.net.net_active || g.current == app.net.seat)
        });
        if anim_active || !buy_pending {
            app.buy_wait = 0.0;
        } else {
            app.buy_wait += dt;
        }
        app.toss_t = (app.toss_t - dt).max(0.0);
        // title-deed popup: the moment the current player's pawn stands on an
        // unowned buyable space, its deed appears centre screen for one second
        if let Some(g) = app.game.as_ref() {
            let pos = g.players[g.current].pos;
            if app.last_seen_pos != Some(pos) {
                app.last_seen_pos = Some(pos);
                let buyable = matches!(crate::game::BOARD[pos].kind,
                    crate::game::TileKind::Property | crate::game::TileKind::Railroad | crate::game::TileKind::Utility);
                if buyable && g.owner[pos].is_none() {
                    app.deed_pop = Some((pos, app.time + 1.0));
                }
            }
        }
        if let Some((pi, x, z, _)) = moving {
            app.last_move = Some((pi, x, z));
        }
        if app.anim.is_none() && app.focus < 0.03 {
            app.last_move = None;
        }

        // ---------------- input & logic ----------------
        let mut want_build = false;
        let human_turn = app.game.as_ref().map(|g| g.phase != Phase::GameOver && !g.cur().is_ai()).unwrap_or(false);
        // during a debt this client's seat is the debtor: the M/T/B menus and
        // the bankruptcy button belong to them, even when it is not their turn
        let debt_menu = {
            let g = app.game.as_ref();
            g.map(|g| g.phase == Phase::Debt && g.debt.as_ref().map(|d| {
                if app.net.net_active { d.p == app.net.seat }
                else { g.players[d.p].kind == Kind::Human }
            }).unwrap_or(false)).unwrap_or(false)
        };
        // modal menus block game hotkeys so nothing fires behind them
        let modal = app.opt_open || app.mort_menu || app.build_menu || app.trade.open
            || app.net.popup.is_some() || app.net.screen == NetScreen::Panel;

        if app.game.is_some() {
            let cur_ai = {
                let g = app.game.as_ref().unwrap();
                g.phase != Phase::GameOver && g.cur().is_ai()
            };
            // a debt can open against an AI player who is NOT the current
            // one ("collect from each player" card): the AI policy resolves
            // it even while a human is mid-turn
            let debt_ai = {
                let g = app.game.as_ref().unwrap();
                g.phase == Phase::Debt
                    && g.debt.as_ref().map(|d| g.players[d.p].is_ai()).unwrap_or(false)
            };
            // an auction can run while the current player is human (they
            // passed on a buy): the AI bidders must still act
            let auc_ai = {
                let g = app.game.as_ref().unwrap();
                g.phase == Phase::Auction
                    && g.auction.as_ref().map(|a| g.players[a.turn].is_ai()).unwrap_or(false)
            };

            if (cur_ai || debt_ai || auc_ai) && !anim_active && !app.net.net_active {
                app.ai_timer -= dt;
                if app.ai_timer <= 0.0 {
                    app.ai_timer = 0.85;
                    let before = snap_positions(app.game.as_ref().unwrap());
                    app.game.as_mut().unwrap().ai_next_action();
                    if let Some(a) = make_anim(app.game.as_ref().unwrap(), &before) {
                        app.anim = Some(a);
                    }
                }
            }

            // human actions
            let phase = app.game.as_ref().unwrap().phase;
            let awaiting_end = app.game.as_ref().unwrap().awaiting_end;
            if !cur_ai && phase != Phase::GameOver && !anim_active && !modal {
                let net_on = app.net.net_active;
                let my_turn = !net_on || app.game.as_ref().unwrap().current == app.net.seat;
                if net_on && my_turn {
                    // network game: send intentions for OUR seat only; the
                    // server validates and broadcasts the new state back
                    match phase {
                        Phase::Roll => {
                            let in_jail = app.game.as_ref().unwrap().cur().in_jail;
                            let jail_opts = app.game.as_ref().unwrap().has_jail_options();
                            if inp.pressed_key(Key::J) && in_jail && jail_opts {
                                net_send(app, NetCmd::Act { a: "jail".into(), space: None });
                            }
                            if inp.pressed_key(Key::Space) && !awaiting_end {
                                net_send(app, NetCmd::Act { a: "roll".into(), space: None });
                            }
                            if inp.pressed_key(Key::E) && awaiting_end {
                                net_send(app, NetCmd::Act { a: "end".into(), space: None });
                            }
                        }
                        Phase::Buy => {
                            if inp.pressed_key(Key::B) {
                                net_send(app, NetCmd::Act { a: "buy".into(), space: None });
                            }
                            if inp.pressed_key(Key::P) {
                                net_send(app, NetCmd::Act { a: "pass".into(), space: None });
                            }
                        }
                        Phase::Auction => {
                            // on the bidder's turn: B +10, N +50, P pass out
                            if inp.pressed_key(Key::B) {
                                let amt = app.game.as_ref().map(|g| auc_bid_amount(g, 10));
                                if let Some(a) = amt { auc_act(app, Some(a)); }
                            }
                            if inp.pressed_key(Key::N) {
                                let amt = app.game.as_ref().map(|g| auc_bid_amount(g, 50));
                                if let Some(a) = amt { auc_act(app, Some(a)); }
                            }
                            if inp.pressed_key(Key::P) {
                                auc_act(app, None);
                            }
                        }
                        _ => {}
                    }
                    if inp.pressed_key(Key::H) {
                        let pick = { let g = app.game.as_ref().unwrap(); build_pick(g, &mut app.build_cycle) };
                        match pick {
                            Some(s) => net_send(app, NetCmd::Act { a: "build".into(), space: Some(s) }),
                            None => app.game.as_mut().unwrap().log("NOTHING TO BUILD (NEED A COMPLETE COLOR GROUP)".to_string()),
                        }
                    }
                }
                let human = !net_on && !app.game.as_ref().unwrap().cur().is_ai();
                if human {

                    match phase {
                        Phase::Roll => {
                            let in_jail = app.game.as_ref().unwrap().cur().in_jail;
                            let jail_opts = app.game.as_ref().unwrap().has_jail_options();
                            if inp.pressed_key(Key::J) && in_jail && jail_opts {
                                app.game.as_mut().unwrap().pay_jail_fee();
                            }
                            if inp.pressed_key(Key::Space) {
                                let before = snap_positions(app.game.as_ref().unwrap());
                                app.game.as_mut().unwrap().roll();
                                if let Some(a) = make_anim(app.game.as_ref().unwrap(), &before) {
                                    app.anim = Some(a);
                                }
                            }
                            if inp.pressed_key(Key::E) && awaiting_end {
                                app.game.as_mut().unwrap().end_turn();
                            }
                        }
                        Phase::Buy => {
                            if inp.pressed_key(Key::B) {
                                let cur = app.game.as_ref().unwrap().current;
                                app.game.as_mut().unwrap().do_buy(cur);
                            }
                            if inp.pressed_key(Key::P) {
                                app.game.as_mut().unwrap().pass_buy();
                            }
                        }
                        Phase::Debt => {
                            // K: the debtor declares bankruptcy when raising
                            // the money is hopeless (the banner button too)
                            if inp.pressed_key(Key::K) && debt_menu {
                                local_declare_bankruptcy(app);
                            }
                        }
                        Phase::Auction => {
                            if inp.pressed_key(Key::B) {
                                let amt = app.game.as_ref().map(|g| auc_bid_amount(g, 10));
                                if let Some(a) = amt { auc_act(app, Some(a)); }
                            }
                            if inp.pressed_key(Key::N) {
                                let amt = app.game.as_ref().map(|g| auc_bid_amount(g, 50));
                                if let Some(a) = amt { auc_act(app, Some(a)); }
                            }
                            if inp.pressed_key(Key::P) {
                                auc_act(app, None);
                            }
                        }
                        _ => {}
                    }
                    if inp.pressed_key(Key::H) {
                        want_build = true;
                    }
                }
            }

            if app.game.as_ref().unwrap().phase == Phase::GameOver
                && !app.net.net_active
                && inp.pressed_key(Key::N)
            {
                app.game = None;
            }
        }
        if want_build {
            human_build(app);
        }

        // ---- mouse state ----
        // Position: Pass mode + manual bounds check so hover doesn't stick to
        // the window edge when the cursor is outside (Clamp clamped out-of-bounds
        // coordinates and caused phantom hovers/clicks near the border).
        let mpos = inp.mouse;
        // Click: event-latched in the vendored minifb, so even a fast
        // press+release that happens between two frames still registers.
        let mouse_clicked = inp.clicked;

        // ---- shoutbox ----
        // C toggles the box (anywhere while connected); clicking it focuses
        // the input; while focused it swallows ALL game/menu input.
        let shout_vis = shoutbox_visible(&app);
        if inp.pressed_key(Key::C) && !app.net.chat_focus
            && (app.net.connected || !app.net.room.is_empty())
        {
            app.net.chat_open = !app.net.chat_open;
            if !app.net.chat_open {
                app.net.chat_focus = false;
                app.net.chat_input.clear();
            }
        }
        let shout_shift = if buy_card_up(&app) || auc_up(&app) { ui::ig::BUY_CARD_H + 8 } else { 0 };
        let shout_in = mpos.map_or(false, |(mx, my)| ui::in_shoutbox(mx, my, W, H, shout_shift));
        if shout_vis && mouse_clicked && shout_in && !app.net.chat_focus {
            app.net.chat_focus = true;
            inp.chars.clear();
        }
        if app.net.chat_focus && shout_vis {
            if mouse_clicked && !shout_in {
                app.net.chat_focus = false;
            } else {
                chat_type(app, inp);
            }
        } else if app.game.is_none() {
            let nsc = app.net.screen;
            let popup_on = app.net.popup.is_some();
            if nsc != NetScreen::Menu {
                // never keep characters typed outside the menu's text fields
                inp.chars.clear();
            }
            if popup_on {
                // ---- popup: modal over the menu, kind-aware ----
                let kind_join = matches!(app.net.popup, Some(NetPopup::Joined(_)));
                let kind_resume = matches!(app.net.popup, Some(NetPopup::ResumeSaved));
                let passive = matches!(app.net.popup,
                    Some(NetPopup::Waiting) | Some(NetPopup::Started)
                        | Some(NetPopup::Ended(_)) | Some(NetPopup::Left(_)));
                let hov = mpos.and_then(|(mx, my)| ui::net_popup_hit(mx, my, W, H));
                if mouse_clicked || (passive && !inp.pressed.as_slice().is_empty()) {
                    if kind_join && hov == Some(ui::NetPopupAction::Join) { net_enter_game(app); }
                    else if kind_resume && hov == Some(ui::NetPopupAction::Join) { net_resume_saved(app); }
                    else if kind_resume && hov == Some(ui::NetPopupAction::Later) { net_keep_saved(app); }
                    else { app.net.popup = None; }
                }
                if !passive {
                    if inp.pressed_key(Key::Y) {
                        if kind_resume { net_resume_saved(app); } else { net_enter_game(app); }
                    }
                    if inp.pressed_key(Key::N) && kind_resume {
                        net_keep_saved(app);
                    }
                }
            } else if nsc == NetScreen::Menu {
                if app.net.dir_menu || app.net.srv_menu {
                    // the directory / server overlays sit on top of the
                    // network menu: clicks and typing must never reach the
                    // fields and buttons underneath
                    if inp.pressed_key(Key::Escape) {
                        app.net.dir_menu = false;
                        app.net.srv_menu = false;
                        app.net.srv_focus = None;
                        app.net.srv_confirm = false;
                    }
                    // typing goes into the SERVER overlay's address fields
                    // when one is focused; everywhere else chars are dropped
                    if app.net.srv_menu && !app.net.srv_confirm {
                        if let Some(f) = app.net.srv_focus {
                            // Ctrl+V: same latch as the network menu fields
                            let ctrl = inp.held_key(Key::Ctrl) || inp.pressed_key(Key::Ctrl);
                            if ctrl && inp.pressed_key(Key::V) {
                                if let Some(txt) = paste.take() {
                                    let field = if f == 0 { &mut app.net.srv_ip } else { &mut app.net.srv_port };
                                    field.clear();
                                    for c in txt.chars() {
                                        if srv_field_ok(f, c) && field.chars().count() < srv_field_limit(f) {
                                            field.push(c);
                                        }
                                    }
                                }
                            }
                            let chars: Vec<char> = std::mem::take(&mut inp.chars);
                            let field = if f == 0 { &mut app.net.srv_ip } else { &mut app.net.srv_port };
                            for c in chars {
                                if srv_field_ok(f, c) && field.chars().count() < srv_field_limit(f) {
                                    field.push(c);
                                }
                            }
                            if inp.pressed.as_slice().contains(&Key::Backspace) {
                                field.pop();
                            }
                            if inp.pressed_key(Key::Enter) {
                                srv_save_external(app);
                            }
                        } else {
                            inp.chars.clear();
                        }
                    } else {
                        inp.chars.clear();
                    }
                    if app.net.dir_menu {
                        let dh = mpos.map(|(mx, my)| ui::dir_menu_hit(mx, my, W, H)).unwrap_or(ui::DirHit::None);
                        if mouse_clicked {
                            match dh {
                                ui::DirHit::Row(i) => {
                                    // explicit click: switch to that public server
                                    if let Some(d) = app.net.dir_servers.get(i) {
                                        if let Some((host, port)) = parse_server_addr(&d.addr) {
                                            app.net.addr = host;
                                            app.net.port = port.map(|p| p.to_string()).unwrap_or_else(|| "7777".into());
                                            app.net.dir_menu = false;
                                            net_connect(app);
                                        }
                                    }
                                }
                                ui::DirHit::Refresh => net_send(app, NetCmd::Directory),
                                ui::DirHit::Close => app.net.dir_menu = false,
                                ui::DirHit::None => {}
                            }
                        }
                    }
                    if app.net.srv_menu {
                        // while the publish confirmation is up it is modal:
                        // only OK / CANCEL answer, never what is behind it
                        let sh = mpos.map(|(mx, my)| ui::srv_menu_hit(mx, my, W, H, app.net.srv_confirm))
                            .unwrap_or(ui::SrvHit::None);
                        if mouse_clicked {
                            match sh {
                                ui::SrvHit::Field(i) => { app.net.srv_focus = Some(i); app.net.srv_note.clear(); }
                                ui::SrvHit::Save => srv_save_external(app),
                                ui::SrvHit::Detect => {
                                    // ask the SERVER (loopback) to look up the
                                    // external IP via public echo services;
                                    // the reply prefills the field, SAVE keeps it
                                    if !app.net.srv_detecting {
                                        app.net.srv_detecting = true;
                                        app.net.srv_note.clear();
                                        net_send(app, NetCmd::DetectIp);
                                    }
                                }
                                ui::SrvHit::Toggle => {
                                    let cur = app.net.srv_info.as_ref().map(|i| i.advertising).unwrap_or(false);
                                    if cur {
                                        // switching OFF is always safe - do it at once
                                        net_send(app, NetCmd::SetAdvertise(false));
                                    } else {
                                        // switching ON publishes to the world:
                                        // confirm first ("are you sure?")
                                        app.net.srv_confirm = true;
                                    }
                                }
                                ui::SrvHit::ConfirmYes => {
                                    app.net.srv_confirm = false;
                                    net_send(app, NetCmd::SetAdvertise(true));
                                }
                                ui::SrvHit::ConfirmNo => app.net.srv_confirm = false,
                                ui::SrvHit::Close => {
                                    app.net.srv_menu = false;
                                    app.net.srv_focus = None;
                                    app.net.srv_confirm = false;
                                }
                                ui::SrvHit::None => app.net.srv_focus = None,
                            }
                        }
                    }
                } else if app.rules_menu {
                    // the house-rules modal sits on top of the network menu:
                    // only its rows / DONE answer; clicks and typing must
                    // never reach the fields and buttons underneath
                    inp.chars.clear();
                    if mouse_clicked {
                        let ih = mpos.map(|(mx, my)| ui::ig::hit(mx, my, &rules_menu_hitctx(&app, false))).unwrap_or(IHit::None);
                        match ih {
                            IHit::RulesRow(i) => toggle_rules(app, i),
                            IHit::RulesDone => { app.rules_menu = false; }
                            _ => {}
                        }
                    }
                } else {
                // ---- network menu: text fields + buttons ----
                let nh = mpos.map(|(mx, my)| ui::net_menu_hit(mx, my, W, H)).unwrap_or(ui::NetHit::None);
                if mouse_clicked {
                    match nh {
                        ui::NetHit::Field(i) => app.net.focus = Some(i),
                        ui::NetHit::Connect => net_connect(app),
                        ui::NetHit::Host => net_host_game(app),
                        ui::NetHit::Join => net_join_game(app),
                        ui::NetHit::Game(i) => {
                            let req = app.net.games.get(i)
                                .filter(|g| !g.started && app.net.connected)
                                .map(|g| (g.name.clone(), net_player_name(&app)));
                            if let Some((game, name)) = req {
                                app.net.status = format!("JOINING '{}' ...", game);
                                app.net.status_err = false;
                                net_send(app, NetCmd::JoinGame { game, name });
                            }
                        }
                        ui::NetHit::Rules => {
                            // house rules for the game about to be hosted -
                            // the same modal as the local start menu's RULES
                            app.rules_menu = true;
                        }
                        ui::NetHit::Public => {
                            // public-server directory overlay; the connected
                            // server relays the ping-verified list
                            if app.net.connected {
                                app.net.dir_menu = true;
                                net_send(app, NetCmd::Directory);
                            }
                        }
                        ui::NetHit::Server => {
                            // host-machine settings: loopback connections only
                            if app.net.connected {
                                if addr_is_loopback(app) {
                                    // fresh overlay state; the address fields
                                    // are filled by the ServerInfo reply
                                    app.net.srv_ip.clear();
                                    app.net.srv_port.clear();
                                    app.net.srv_focus = None;
                                    app.net.srv_confirm = false;
                                    app.net.srv_err.clear();
                                    app.net.srv_note.clear();
                                    app.net.srv_detecting = false;
                                    app.net.srv_menu = true;
                                    net_send(app, NetCmd::ServerInfo);
                                } else {
                                    // say WHY nothing happens - a silent no-op
                                    // read as a broken menu
                                    app.net.status = "SERVER SETTINGS NEED A CONNECTION VIA LOCALHOST (127.0.0.1) - RECONNECT USING 127.0.0.1 OR LOCALHOST".into();
                                    app.net.status_err = true;
                                }
                            }
                        }
                        ui::NetHit::Back => {
                            app.net.screen = NetScreen::Off;
                            app.net.focus = None;
                            // leave the network screen: don't keep its status
                            // line ("CONNECTING ...", errors) on the menu
                            app.net.status.clear();
                            app.net.status_err = false;
                        }
                        ui::NetHit::None => app.net.focus = None,
                    }
                }
                if let Some(f) = app.net.focus {
                    // Ctrl+V: paste from the system clipboard (IP / URL / names)
                    // Ctrl+V: held OR pressed-in-this-frame (the browser shell
                    // injects both at once, and the keys may be released
                    // between two frames, so held alone can miss the latch)
                    let ctrl = inp.held_key(Key::Ctrl) || inp.pressed_key(Key::Ctrl);
                    if ctrl && inp.pressed_key(Key::V) {
                        let lim = net_field_limit(f);
                        let ok = net_field_ok(f);
                        match paste.take() {
                            Some(txt) => {
                                let field = net_field_mut(app, f);
                                for c in txt.chars() {
                                    if ok(c) && field.chars().count() < lim { field.push(c); }
                                }
                                app.net.status = "PASTED FROM CLIPBOARD".into();
                                app.net.status_err = false;
                            }
                            None => {
                                app.net.status = "NO CLIPBOARD TOOL (INSTALL XCLIP, XSEL OR WL-PASTE)".into();
                                app.net.status_err = true;
                            }
                        }
                    }
                    // typed characters arrive via the minifb input callback
                    let chars: Vec<char> = std::mem::take(&mut inp.chars);
                    let lim = net_field_limit(f);
                    let ok = net_field_ok(f);
                    let field = net_field_mut(app, f);
                    for c in chars {
                        if ok(c) && field.chars().count() < lim { field.push(c); }
                    }
                    if inp.pressed.as_slice().contains(&Key::Backspace) {
                        field.pop();
                    }
                } else {
                    // no field focused: drop stale characters so they never
                    // land in a field later
                    inp.chars.clear();
                }
                }
            } else if nsc == NetScreen::Panel {
                // ---- lobby panel over the menu ----
                if app.rules_menu {
                    // the rules menu is modal on top of the lobby: only its
                    // rows / DONE answer, clicks must never reach the lobby
                    // buttons underneath
                    if inp.pressed_key(Key::Enter) {
                        app.rules_menu = false;
                    }
                    if mouse_clicked {
                        let ih = mpos.map(|(mx, my)| ui::ig::hit(mx, my, &rules_menu_hitctx(&app, true))).unwrap_or(IHit::None);
                        match ih {
                            IHit::RulesRow(i) => toggle_rules(app, i),
                            IHit::RulesDone => { app.rules_menu = false; }
                            _ => {}
                        }
                    }
                } else {
                    let act = {
                        let pv = net_panel_view(&app);
                        mpos.and_then(|(mx, my)| ui::net_panel_hit(mx, my, &pv, W, H))
                    };
                    if mouse_clicked {
                        if let Some(a) = act { net_panel_action(app, a); }
                    }
                }
            } else if let Some((mx, my)) = mpos {
                if app.rules_menu {
                    // the house-rules menu is modal on top of the start menu:
                    // only its rows / DONE answer, clicks must never reach the
                    // player rows or the START button underneath
                    if mouse_clicked {
                        let ih = ui::ig::hit(mx, my, &rules_menu_hitctx(&app, false));
                        match ih {
                            IHit::RulesRow(i) => toggle_rules(app, i),
                            IHit::RulesDone => { app.rules_menu = false; }
                            _ => {}
                        }
                    }
                } else {
                let hov = ui::layout::hit(mx, my, app.count);

                match hov {
                    ui::Hit::Row(i) | ui::Hit::Pill(i) if i < app.count => app.sel = i,
                    _ => {}
                }
                if mouse_clicked {
                    match hov {
                        ui::Hit::Count(n) => { app.count = n; app.sel = app.sel.min(n - 1); }
                        ui::Hit::Row(i) | ui::Hit::Pill(i) if i < app.count => {
                            app.kinds[i] = match app.kinds[i] { Kind::Human => Kind::Ai, Kind::Ai => Kind::Human };
                        }
                        ui::Hit::Lang(li) => { app.lang = LANG_ORDER[li]; }
                        ui::Hit::Net => {
                            if app.net.client.is_some() { app.net.screen = NetScreen::Panel; }
                            else { app.net.screen = NetScreen::Menu; }
                            app.net.focus = None;
                        }
                        ui::Hit::Rules => { app.rules_menu = true; }
                        ui::Hit::Start => {
                            let seed = crate::seed_now();
                            app.game = Some(Game::new_lang(app.kinds, app.count, seed, app.lang));
                            app.game.as_mut().unwrap().rules = app.rules;
                            // local game: any stale network status is noise now
                            app.net.status.clear();
                            app.net.status_err = false;
                            note_toss(app);
                            app.ai_timer = 1.0;
                            app.mort_menu = false; app.build_menu = false;
                            app.opt_open = false;
                            trade_clear(app);
                            app.anim = None;
                            app.focus = 0.0;
                            app.last_move = None;
                            // reset camera: the menu auto-rotates cam_azim, so without
                            // this the game could start viewed from the "back side"
                            app.cam_azim = 20.0;
                            app.cam_elev = 42.0;
                            app.cam_dist = 15.0;
                        }
                        _ => {}
                    }
                }
                }
            }

            // ---- keyboard (setup only) ----
            if nsc == NetScreen::Off && !popup_on {
            if inp.pressed_key(Key::Up) && app.sel > 0 { app.sel -= 1; }
            // sel == count selects the language row
            if inp.pressed_key(Key::Down) && app.sel + 1 <= app.count { app.sel += 1; }
            if app.sel < app.count {
                if inp.pressed_key(Key::Left) || inp.pressed_key(Key::Right) {
                    app.kinds[app.sel] = match app.kinds[app.sel] {
                        Kind::Human => Kind::Ai,
                        Kind::Ai => Kind::Human,
                    };
                }
            } else {
                // language row: cycle US -> NL -> UK -> DE -> US
                if inp.pressed_key(Key::Right) || inp.pressed_key(Key::Left) {
                    let cur = LANG_ORDER.iter().position(|&l| l == app.lang).unwrap_or(0);
                    let dir = if inp.pressed_key(Key::Right) { 1 } else { 3 };
                    app.lang = LANG_ORDER[(cur + dir) % 4];
                }
            }
            if inp.pressed_key(Key::Key2) { app.count = 2; app.sel = app.sel.min(1); }
            if inp.pressed_key(Key::Key3) { app.count = 3; app.sel = app.sel.min(2); }
            if inp.pressed_key(Key::Key4) { app.count = 4; app.sel = app.sel.min(3); }
            if app.rules_menu && inp.pressed_key(Key::Enter) {
                app.rules_menu = false;
            } else if inp.pressed_key(Key::Enter) {
                let seed = crate::seed_now();
                app.game = Some(Game::new_lang(app.kinds, app.count, seed, app.lang));
                app.game.as_mut().unwrap().rules = app.rules;
                // local game: any stale network status is noise now
                app.net.status.clear();
                app.net.status_err = false;
                note_toss(app);
                app.ai_timer = 1.0;
                app.mort_menu = false; app.build_menu = false;
                app.opt_open = false;
                trade_clear(app);
                app.anim = None;
                app.focus = 0.0;
                app.last_move = None;
            }
            }
        } else {
            // the game ending closes any open menu
            if app.game.as_ref().unwrap().phase == Phase::GameOver
                && (app.trade.open || app.trade.await_resp)
            {
                trade_clear(app);
            }

            // ---- in-game menus (options / trade / mortgage) ----
            // hit-test context for everything visible in-game
            let (buy_showing, end_show, mort_rows, game_over, trade_rows, auc_showing) = {
                let g = app.game.as_ref().unwrap();
                let my_seat_turn = !app.net.net_active || g.current == app.net.seat;
                // the buy popup belongs to the player whose turn it is only,
                // and only after the pawn has stood on the property a beat
                let human_buy = buy_card_up(&app);
                let end_show = g.phase == Phase::Roll && g.awaiting_end && !g.cur().is_ai()
                    && my_seat_turn && !anim_active;
                let tgt = app.trade.target.min(g.players.len() - 1);
                let actor = menu_actor(app);
                let tr = if app.trade.open {
                    g.player_props(actor).len().max(g.player_props(tgt).len())
                } else { 0 };
                let auc_showing = g.phase == Phase::Auction;
                (human_buy && g.buy_space.is_some(), end_show, g.player_props(actor).len(),
                 g.phase == Phase::GameOver, tr, auc_showing)
            };
            // The prompt pill doubles as a ROLL button: clickable exactly when
            // it is showing a roll request, it is our turn, and nothing (modal,
            // animation, buy/trade popup) is covering the board. Shared helper
            // so the hit-test context and the click handler always agree.
            let roll_prompt = roll_prompt_state(app, anim_active, buy_showing);
            // popup over the game: kind-aware; passive notices dismiss on
            // any key, Y/N answer the interactive ones
            if app.net.popup.is_some() {
                let kind_resume = matches!(app.net.popup, Some(NetPopup::ResumeSaved));
                let kind_trade = matches!(app.net.popup, Some(NetPopup::TradeOffer { .. }));
                let passive = matches!(app.net.popup,
                    Some(NetPopup::Waiting) | Some(NetPopup::Started)
                        | Some(NetPopup::Ended(_)) | Some(NetPopup::Left(_)));
                if passive && !inp.pressed.as_slice().is_empty() {
                    app.net.popup = None;
                } else if !passive {
                    if inp.pressed_key(Key::Y) {
                        if kind_trade {
                            net_send(app, NetCmd::TradeResp { ok: true });
                            app.net.popup = None;
                        } else if kind_resume { net_resume_saved(app); } else { net_enter_game(app); }
                    }
                    if inp.pressed_key(Key::N) && (kind_resume || kind_trade) {
                        if kind_trade {
                            net_send(app, NetCmd::TradeResp { ok: false });
                            app.net.popup = None;
                        } else {
                            net_keep_saved(app);
                        }
                    }
                }
            }
            // the house-rules menu closes with Escape / Enter like other menus
            let rules_was_open = app.rules_menu;
            if rules_was_open
                && (inp.pressed_key(Key::Escape)
                    || inp.pressed_key(Key::Enter))
            {
                app.rules_menu = false;
            }
            // Escape peels back one layer: an open sub-menu closes first, then
            // an in-play game (or a joined net room) is abandoned back to the
            // start menu. Only the start menu itself exits the program.
            if !rules_was_open && inp.pressed_key(Key::Escape) {
                if escape_press(app) {
                    app.quit = true;
                }
            }
            if app.net.popup.is_none() && inp.pressed_key(Key::Tab) {
                app.opt_open = !app.opt_open;
                if app.opt_open { app.mort_menu = false; app.build_menu = false; trade_clear(app); }
            }
            // T opens/closes the trade menu: your turn only (or: you are the
            // debtor raising the money), no buy popup up
            if inp.pressed_key(Key::T)
                && (human_turn || debt_menu) && !anim_active && !buy_showing && app.net.popup.is_none()
            {
                if app.net.net_active && app.trade.await_resp {
                    // T while waiting: withdraw the pending network offer
                    net_send(app, NetCmd::TradeCancel);
                    app.trade.await_resp = false;
                } else if app.trade.open {
                    trade_clear(app);
                } else {
                    open_trade_menu(app);
                }
            }
            let hctx = ui::HitCtx {
                bld: app.build_menu,
                bld_rows: app.game.as_ref().map(|g| g.build_menu_spaces(menu_actor(app)).len()).unwrap_or(0),
                w: W, h: H,
                buy: buy_showing,
                buy_rect: ui::ig::buy_slot(W, H),
                end: end_show,
                mort: app.mort_menu,
                mort_rows,
                debt_banner: debt_menu,
                opt_open: app.opt_open,
                game_over,
                trade: app.trade.open,
                trade_await: app.trade.await_resp,
                trade_rows,
                net_popup: app.net.popup.is_some(),
                net_panel: app.net.screen == NetScreen::Panel,
                rules_menu: app.rules_menu,
                auc: auc_showing,
                // the prompt pill is a click-to-roll button while it asks for
                // a roll and no modal/animation is on top of it
                roll_pill: roll_prompt.is_roll,
                roll_text: roll_prompt.text.clone(),
                deed_rects: app.game.as_ref().map(|g| {
                    let owner = app.deed_view.unwrap_or(g.current).min(g.players.len() - 1);
                    let layout = ui::deed_panel_layout(g, owner, W, H);
                    layout.cards.iter().map(|r| (r.x, r.y, r.w, r.h, r.space)).collect()
                }).unwrap_or_default(),
                player_cards: app.game.as_ref().map(|g| {
                    let owner = app.deed_view.unwrap_or(g.current).min(g.players.len() - 1);
                    ui::player_card_rects(g, owner, W, H)
                }).unwrap_or_default(),
                inspect_rect: if app.deed_inspect.is_some() {
                    Some(ui::deed_inspect_rect(W, H))
                } else {
                    None
                },
                // the inspect popup's action buttons live below the card, but
                // only when no modal menu covers the popup (menus are checked
                // first in the hit test anyway) and the actor is this client
                inspect_actions: app.deed_inspect.is_some() && !modal && actor_is_me(app),
                np_host: app.net.host,
                np_started: app.net.started,
                np_active: app.net.net_active,
                np_humans: ui::lobby_humans(&app.net.lobby),
            };
            let ihit = match mpos {
                Some((mx, my)) => ui::ig::hit(mx, my, &hctx),
                None => IHit::None,
            };
            // ---- board drag: press-and-hold on the bare board (no UI under
            // the cursor) grabs the camera. Horizontal drag spins the board
            // so it follows the mouse; vertical drag tilts: down = higher
            // view (more top-down), up = lower view (more edge-on). The grab
            // only starts on empty board, so UI clicks never steer the camera.
            if inp.mouse_down {
                match (app.cam_drag, inp.mouse) {
                    (None, Some(p)) if matches!(ihit, IHit::None) => {
                        app.cam_drag = Some(p);
                    }
                    (Some(prev), Some(p)) => {
                        let dx = (p.0 - prev.0) as f32;
                        let dy = (p.1 - prev.1) as f32;
                        app.cam_azim -= dx * 0.35;
                        app.cam_elev = (app.cam_elev + dy * 0.25).clamp(18.0, 70.0);
                        app.cam_drag = Some(p);
                    }
                    // pointer left the window mid-drag: drop the grab (a
                    // re-grab happens where the pointer comes back in)
                    _ => app.cam_drag = None,
                }
            } else {
                app.cam_drag = None;
            }
            if mouse_clicked {
                // a passive notice swallows the click and disappears
                if matches!(app.net.popup,
                    Some(NetPopup::Waiting) | Some(NetPopup::Started)
                        | Some(NetPopup::Ended(_)) | Some(NetPopup::Left(_)))
                    && !matches!(ihit, IHit::NetPopup(_))
                {
                    app.net.popup = None;
                }
                // clicking the green network strip parks the local game and
                // opens the lobby panel - the connection stays alive
                if app.game.is_some() && !buy_showing && app.net.connected
                    && !app.net.net_active && !app.net.lobby.is_empty()
                    && !app.net.started && app.net.popup.is_none()
                {
                    if let Some((mx, my)) = mpos {
                        let (sx, sy, sw, sh) = ui::net_strip_rect(&net_waiting_line(&app));
                        if mx >= sx && mx < sx + sw && my >= sy && my < sy + sh {
                            park_local_for_net(app);
                        }
                    }
                }
                match ihit {
                    IHit::Buy => {
                        // in a network game the click is an INTENTION: the
                        // server decides, the client never mutates game state
                        if app.net.net_active {
                            net_send(app, NetCmd::Act { a: "buy".into(), space: None });
                        } else if let Some(g) = app.game.as_mut() {
                            g.do_buy(g.current);
                        }
                    }
                    IHit::DebtBankrupt => {
                        // the banner button belongs to the debtor's seat only
                        if debt_menu {
                            local_declare_bankruptcy(app);
                        }
                    }
                    IHit::Pass => {
                        if app.net.net_active {
                            net_send(app, NetCmd::Act { a: "pass".into(), space: None });
                        } else if let Some(g) = app.game.as_mut() {
                            g.pass_buy();
                        }
                    }
                    IHit::DeedCard(space) => {
                        // during my turn: click a deed in the panel -> left-side popup
                        if let Some(g) = app.game.as_ref() {
                            let my_turn = !g.players[g.current].is_ai();
                            if my_turn && app.deed_inspect == Some(space) {
                                app.deed_inspect = None; // click again to dismiss
                            } else if my_turn {
                                app.deed_inspect = Some(space);
                            }
                        }
                    }
                    IHit::PlayerCard(player) => {
                        // during my turn: click another player -> show their deeds
                        if let Some(g) = app.game.as_ref() {
                            let my_turn = !app.net.net_active || g.current == app.net.seat;
                            if my_turn {
                                if app.deed_view == Some(player) {
                                    app.deed_view = None; // back to current player
                                } else {
                                    app.deed_view = Some(player);
                                }
                                app.deed_inspect = None; // close popup when switching
                            }
                        }
                    }
                    IHit::DeedInspect => {
                        // click the popup itself to dismiss
                        app.deed_inspect = None;
                    }
                    IHit::InspectClose => {
                        // the CLOSE button under the inspect popup
                        app.deed_inspect = None;
                    }
                    IHit::InspectMortgage => {
                        // on-the-fly mortgage/unmortgage straight from the
                        // inspect popup: acts on the shown deed, no menu detour
                        if let Some(space) = app.deed_inspect {
                            let actor = menu_actor(app);
                            // only our own deeds can be acted on: viewing
                            // another player's panel must not mortgage theirs
                            let mine = app.game.as_ref()
                                .map(|g| g.owner[space] == Some(actor)).unwrap_or(false);
                            let unm = app.game.as_ref()
                                .map(|g| g.mortgaged[space]).unwrap_or(false);
                            if !mine {
                                if let Some(g) = app.game.as_mut() {
                                    g.log("NOT YOUR DEED - NOTHING TO MORTGAGE".to_string());
                                }
                                app.deed_inspect = None;
                            } else if app.net.net_active {
                                // the server validates and applies the action
                                net_send(app, NetCmd::Act {
                                    a: if unm { "unmortgage" } else { "mortgage" }.into(),
                                    space: Some(space),
                                });
                            } else if let Some(g) = app.game.as_mut() {
                                let ok = if unm {
                                    g.unmortgage_property(actor, space)
                                } else {
                                    g.mortgage_property(actor, space)
                                };
                                if !ok {
                                    g.log(if unm {
                                        "CANNOT UNMORTGAGE (NOT ENOUGH CASH)".to_string()
                                    } else {
                                        "CANNOT MORTGAGE (BUILDINGS BUILT)".to_string()
                                    });
                                }
                            }
                            app.deed_inspect = None;
                        }
                    }
                    IHit::EndTurn => {
                        let my = {
                            let g = app.game.as_ref().unwrap();
                            !app.net.net_active || g.current == app.net.seat
                        };
                        if my && !anim_active {
                            if app.net.net_active {
                                net_send(app, NetCmd::Act { a: "end".into(), space: None });
                            } else {
                                app.game.as_mut().unwrap().end_turn();
                            }
                        }
                    }
                    IHit::Roll => {
                        // clicking the prompt pill rolls, same guards as SPACE:
                        // our turn, no animation, nothing modal on top
                        let can = roll_prompt.is_roll && !anim_active
                            && !app.opt_open && !app.mort_menu && !app.build_menu
                            && !app.trade.open && app.net.popup.is_none() && !app.rules_menu;
                        if can {
                            if app.net.net_active {
                                net_send(app, NetCmd::Act { a: "roll".into(), space: None });
                            } else if let Some(g) = app.game.as_mut() {
                                let before = snap_positions(g);
                                g.roll();
                                if let Some(a) = make_anim(g, &before) {
                                    app.anim = Some(a);
                                }
                            }
                        }
                    }
                    IHit::MortRow(k) => { app.mort_sel = k; }
                    IHit::BldClose => app.build_menu = false,
                    IHit::BldUp => app.bld_scroll = app.bld_scroll.saturating_sub(1),
                    IHit::BldDown => {
                        let len = app.game.as_ref()
                            .map(|g| g.build_menu_spaces(menu_actor(app)).len()).unwrap_or(0);
                        app.bld_scroll = (app.bld_scroll + 1)
                            .min(len.saturating_sub(ui::ig::BLD_MAX_ROWS));
                    }
                    IHit::BldPlus(k) | IHit::BldSell(k) => {
                        let plus = ihit == IHit::BldPlus(k);
                        let actor = menu_actor(app);
                        // visible row k -> absolute list position via the scroll
                        let s = match app.game.as_ref() {
                            Some(g) => g.build_menu_spaces(actor).get(app.bld_scroll + k).copied(),
                            None => None,
                        };
                        if let Some(s) = s {
                            if app.net.net_active {
                                // the server validates and applies the transaction
                                net_send(app, NetCmd::Act {
                                    a: if plus { "build" } else { "sell" }.into(),
                                    space: Some(s),
                                });
                            } else if let Some(g) = app.game.as_mut() {
                                let p = actor;
                                let ok = if plus { g.build_house(p, s) } else { g.sell_house(p, s) };
                                if !ok {
                                    g.log(format!("{} NOT POSSIBLE HERE",
                                        if plus { "BUILD" } else { "SELL" }));
                                }
                            }
                        }
                    }
                    IHit::MortMort | IHit::MortUnmort => {
                        let unm = ihit == IHit::MortUnmort;
                        let actor = menu_actor(app);
                        let target = {
                            let g = app.game.as_ref().unwrap();
                            let props = g.player_props(actor);
                            if app.mort_sel < props.len() { Some(props[app.mort_sel]) } else { None }
                        };
                        if let Some(s) = target {
                            if app.net.net_active {
                                // the server validates and applies the action
                                net_send(app, NetCmd::Act {
                                    a: if unm { "unmortgage" } else { "mortgage" }.into(),
                                    space: Some(s),
                                });
                            } else if let Some(g) = app.game.as_mut() {
                                let p = actor;
                                let ok = if unm { g.unmortgage_property(p, s) } else { g.mortgage_property(p, s) };
                                if !ok {
                                    g.log(if unm { "CANNOT UNMORTGAGE (NOT ENOUGH CASH)".to_string() }
                                         else { "CANNOT MORTGAGE (ALREADY MORTGAGED OR BUILDINGS BUILT)".to_string() });
                                }
                            }
                        }
                    }
                    IHit::OptPill => {
                        app.opt_open = !app.opt_open;
                        if app.opt_open { app.mort_menu = false; app.build_menu = false; }
                    }
                    IHit::Opt(i) => match i {
                        0 => {
                            // cycle language US -> NL -> UK -> DE
                            let cur = LANG_ORDER.iter().position(|&l| l == app.lang).unwrap_or(0);
                            app.lang = LANG_ORDER[(cur + 1) % 4];
                            if let Some(g) = app.game.as_mut() { g.language = app.lang; }
                        }
                        1 => app.cam_auto = !app.cam_auto,
                        2 => {
                            // NETWORK: open the lobby panel when connected,
                            // otherwise open the network SETTINGS screen.
                            // A running local game is parked into the save
                            // slot first (resumable from the menu) - the old
                            // "NOT CONNECTED" log line was invisible in the
                            // browser client, i.e. "nothing happened".
                            app.opt_open = false;
                            if app.net.client.is_some() {
                                app.net.screen = NetScreen::Panel;
                            } else {
                                if let Some(loc) = app.game.take() {
                                    app.local_saved = Some(loc);
                                }
                                app.anim = None;
                                app.focus = 0.0;
                                app.last_move = None;
                                app.mort_menu = false;
                                app.build_menu = false;
                                trade_clear(app);
                                app.net.screen = NetScreen::Menu;
                                app.net.status = if app.local_saved.is_some() {
                                    "LOCAL GAME PARKED - RESUME IT FROM THE MENU".to_string()
                                } else {
                                    String::new()
                                };
                                app.net.status_err = false;
                            }
                        }
                        3 => {
                            // TRADE MENU - in network games the offer goes
                            // through the server (same menu as local)
                            app.opt_open = false;
                            if human_turn && !anim_active && !buy_showing && !app.trade.await_resp {
                                open_trade_menu(app);
                            }
                        }
                        4 => {
                            // MORTGAGE MENU - in network games the actions
                            // go through the server
                            app.opt_open = false;
                            if human_turn {
                                app.mort_menu = true;
                                app.mort_sel = 0;
                            }
                        }
                        5 => {
                            app.game = None;
                            app.opt_open = false;
                            app.mort_menu = false; app.build_menu = false;
                            app.anim = None;
                            app.focus = 0.0;
                            app.last_move = None;
                            trade_clear(app);
                        }
                        _ => app.quit = true,
                    },
                    // ---- trade menu clicks ----
                    IHit::TradeScroll(col, dir) => {
                        // clamp the new offset into the list; a click on a
                        // column that does not overflow stays put
                        let (len, cur) = {
                            let g = app.game.as_ref().unwrap();
                            let t = app.trade.target.min(g.players.len() - 1);
                            if col == 0 {
                                (g.player_props(menu_actor(app)).len(), app.trade.give_scroll)
                            } else {
                                (g.player_props(t).len(), app.trade.get_scroll)
                            }
                        };
                        let max = len.saturating_sub(ui::ig::TRADE_MAX_ROWS);
                        let nv = if dir < 0 { cur.saturating_sub(1) } else { (cur + 1).min(max) };
                        if col == 0 { app.trade.give_scroll = nv; } else { app.trade.get_scroll = nv; }
                    }
                    IHit::TradeChip(false, i) => {
                        let s = {
                            let g = app.game.as_ref().unwrap();
                            let p = g.player_props(menu_actor(app));
                            // visible row i -> absolute index via the scroll,
                            // clamped exactly like the drawn window
                            let start = app.trade.give_scroll
                                .min(p.len().saturating_sub(ui::ig::TRADE_MAX_ROWS));
                            p.get(start + i).copied()
                        };
                        if let Some(s) = s {
                            if let Some(pos) = app.trade.give.iter().position(|&v| v == s) {
                                app.trade.give.remove(pos);
                            } else {
                                app.trade.give.push(s);
                            }
                        }
                    }
                    IHit::TradeChip(true, i) => {
                        let s = {
                            let g = app.game.as_ref().unwrap();
                            let t = app.trade.target.min(g.players.len() - 1);
                            let p = g.player_props(t);
                            let start = app.trade.get_scroll
                                .min(p.len().saturating_sub(ui::ig::TRADE_MAX_ROWS));
                            p.get(start + i).copied()
                        };
                        if let Some(s) = s {
                            if let Some(pos) = app.trade.get.iter().position(|&v| v == s) {
                                app.trade.get.remove(pos);
                            } else {
                                app.trade.get.push(s);
                            }
                        }
                    }
                    IHit::TradeCash(side, delta) => {
                        let max = {
                            let g = app.game.as_ref().unwrap();
                            let t = if side == 0 { menu_actor(app) } else { app.trade.target.min(g.players.len() - 1) };
                            g.players[t].cash as i64
                        };
                        let cur = if side == 0 { app.trade.cash_out as i64 } else { app.trade.cash_in as i64 };
                        let nv = (cur + delta as i64 * 50).clamp(0, max) as u32;
                        if side == 0 { app.trade.cash_out = nv; } else { app.trade.cash_in = nv; }
                    }
                    IHit::TradeJail(side, dir) => trade_toggle_jail(app, side, dir),
                    IHit::TradeTgt(dir) => trade_cycle_target(app, dir),
                    IHit::TradePropose => trade_propose(app),
                    IHit::TradeCancel => trade_clear(app),
                    IHit::TradeAccept => trade_finish(app, true),
                    IHit::TradeReject => trade_finish(app, false),
                    IHit::NetPopup(a) => {
                        let kind_join = matches!(app.net.popup, Some(NetPopup::Joined(_)));
                        let kind_resume = matches!(app.net.popup, Some(NetPopup::ResumeSaved));
                        let kind_trade = matches!(app.net.popup, Some(NetPopup::TradeOffer { .. }));
                        match (kind_join, kind_resume, kind_trade, a) {
                            (true, _, _, ui::NetPopupAction::Join) => net_enter_game(app),
                            (_, true, _, ui::NetPopupAction::Join) => net_resume_saved(app),
                            (_, _, true, ui::NetPopupAction::Join) => {
                                net_send(app, NetCmd::TradeResp { ok: true });
                                app.net.popup = None;
                            }
                            (_, true, _, ui::NetPopupAction::Later) => net_keep_saved(app),
                            (_, _, true, ui::NetPopupAction::Later) => {
                                net_send(app, NetCmd::TradeResp { ok: false });
                                app.net.popup = None;
                            }
                            _ => app.net.popup = None,
                        }
                    }
                    IHit::NetPanel(a) => net_panel_action(app, a),
                    IHit::RulesRow(i) => toggle_rules(app, i),
                    IHit::RulesDone => { app.rules_menu = false; }
                    IHit::AucBid(step) => {
                        let amt = app.game.as_ref().map(|g| auc_bid_amount(g, step));
                        if let Some(a) = amt { auc_act(app, Some(a)); }
                    }
                    IHit::AucPass => auc_act(app, None),
                    IHit::GoNew => {
                        if app.net.net_active {
                            if let Some(g) = app.game.as_mut() { g.log("NETWORK GAME: THE HOST CAN RESTART VIA OPTIONS > NETWORK".to_string()); }
                        } else {
                            let seed = crate::seed_now();
                            if let Some(g) = app.game.as_ref() {
                                app.game = Some(Game::new_lang(app.kinds, app.count, seed, g.language));
                                app.game.as_mut().unwrap().rules = app.rules;
                            }
                            // fresh game: any stale network status is noise now
                            app.net.status.clear();
                            app.net.status_err = false;
                            note_toss(app);
                            app.ai_timer = 1.0;
                            app.mort_menu = false; app.build_menu = false;
                            app.opt_open = false;
                            app.anim = None;
                            app.focus = 0.0;
                            app.last_move = None;
                            trade_clear(app);
                        }
                    }
                    IHit::GoMenu => {
                        if app.net.net_active {
                            net_disconnect(app);
                        } else {
                            app.game = None;
                            app.anim = None;
                            app.focus = 0.0;
                            app.last_move = None;
                            trade_clear(app);
                        }
                    }
                    _ => {}
                }
            }

            // ---- trade menu keyboard ----
            if app.net.popup.is_none() && app.trade.open && !app.trade.await_resp {
                if inp.pressed_key(Key::Enter) {
                    trade_propose(app);
                }
            } else if app.net.popup.is_none() && app.trade.open {
                if inp.pressed_key(Key::Y) {
                    trade_finish(app, true);
                } else if inp.pressed_key(Key::N) {
                    trade_finish(app, false);
                }
            }

            // ---- build / sell menu keyboard ----
            // (selling buildings is also how a debtor raises the money)
            if inp.pressed_key(Key::B) && (human_turn || debt_menu) && !anim_active
                && !app.trade.open && app.net.popup.is_none()
                && (!app.net.net_active
                    || app.game.as_ref().map(|g| g.current == app.net.seat).unwrap_or(false)
                    || debt_menu)
                && app.game.as_ref().map(|g| g.phase != Phase::Auction).unwrap_or(false) {
                let openable = app.game.as_ref()
                    .map(|g| !g.build_menu_spaces(menu_actor(app)).is_empty())
                    .unwrap_or(false);
                if app.build_menu {
                    app.build_menu = false;
                } else if openable {
                    app.build_menu = true;
                    app.bld_scroll = 0;
                    app.mort_menu = false;
                    app.opt_open = false;
                }
            }

            // ---- build menu list scrolling (arrow keys; both clients map
            // them, the native client also has on-screen up/down buttons) ----
            if app.build_menu {
                if inp.pressed_key(Key::Up) {
                    app.bld_scroll = app.bld_scroll.saturating_sub(1);
                }
                if inp.pressed_key(Key::Down) {
                    let len = app.game.as_ref()
                        .map(|g| g.build_menu_spaces(g.current).len()).unwrap_or(0);
                    app.bld_scroll = (app.bld_scroll + 1)
                        .min(len.saturating_sub(ui::ig::BLD_MAX_ROWS));
                }
            }

            // ---- mortgage menu keyboard ----
            // (mortgaging is the main way a debtor raises the money)
            let mut m_toggled = false;
            if inp.pressed_key(Key::M) && (human_turn || debt_menu) && !anim_active && !app.trade.open && app.net.popup.is_none() {
                m_toggled = true;
                if app.mort_menu {
                    app.mort_menu = false; app.build_menu = false;
                } else {
                    app.mort_menu = true;
                    app.build_menu = false;
                    app.opt_open = false;
                    app.mort_sel = 0;
                }
            }
            // skip mortgage action on the same frame the menu was toggled
            if app.mort_menu && !m_toggled && app.net.popup.is_none() {
                let props: Vec<usize> = {
                    let g = app.game.as_ref().unwrap();
                    g.player_props(menu_actor(app))
                };
                if props.is_empty() { app.mort_menu = false; app.build_menu = false; }
                if inp.pressed_key(Key::Up) && app.mort_sel > 0 { app.mort_sel -= 1; }
                if inp.pressed_key(Key::Down) && app.mort_sel + 1 < props.len() { app.mort_sel += 1; }
                if !props.is_empty() && app.mort_sel < props.len() {
                    let s = props[app.mort_sel];
                    let p = menu_actor(app);
                    if inp.pressed_key(Key::U) {
                        if app.net.net_active {
                            net_send(app, NetCmd::Act { a: "unmortgage".into(), space: Some(s) });
                        } else {
                            let g = app.game.as_mut().unwrap();
                            if !g.unmortgage_property(p, s) {
                                g.log("CANNOT UNMORTGAGE (NOT ENOUGH CASH)".to_string());
                            }
                        }
                    } else if inp.pressed_key(Key::X) {
                        if app.net.net_active {
                            net_send(app, NetCmd::Act { a: "mortgage".into(), space: Some(s) });
                        } else {
                            let g = app.game.as_mut().unwrap();
                            if !g.mortgage_property(p, s) {
                                g.log("CANNOT MORTGAGE (ALREADY MORTGAGED OR BUILDINGS BUILT)".to_string());
                            }
                        }
                    }
                }
            }
        }

        // camera: slow auto-rotate (menu always; in-game unless disabled or a
        // token is walking); manual arrows in-game only (menu owns them)
        let in_game = app.game.is_some();
        if !in_game || (app.cam_auto && !anim_active && app.cam_drag.is_none()) {
            app.cam_azim += dt * 1.5;
        }
        if in_game {
            if inp.held_key(Key::Left) { app.cam_azim -= dt * 30.0; }
            if inp.held_key(Key::Right) { app.cam_azim += dt * 30.0; }
            if inp.held_key(Key::Up) { app.cam_elev = (app.cam_elev + dt * 25.0).min(70.0); }
            if inp.held_key(Key::Down) { app.cam_elev = (app.cam_elev - dt * 25.0).max(18.0); }
            if inp.held_key(Key::Equal) { app.cam_dist = (app.cam_dist - dt * 8.0).max(9.0); }
            if inp.held_key(Key::Minus) { app.cam_dist = (app.cam_dist + dt * 8.0).min(24.0); }
        }

        // camera focus: while a token walks (and briefly after), glide the
        // orbit target from the board middle toward the moving token and zoom
        // in a little; ease back out when it lands.
        let focus_target = if anim_active { 1.0 } else { 0.0 };
        let rate = if anim_active { 6.0 } else { 2.5 };
        app.focus += (focus_target - app.focus) * (dt * rate).min(1.0);

        // ---------------- render ----------------
        match &app.game {
            None => {
                // rotating board as living backdrop behind the menu.
                scene::set_lang(app.lang);
                scene::set_time(app.time);
                scene::build_scene(scene, &app.preview);
                let cam = Camera::orbit([0.0, 0.0, 0.0], 21.5, 38.0, app.cam_azim * 0.5);
                render::render(fb, zbuf, &cam, &scene, scene::board_textures(), W, H);
                render::post_aa(fb, W, H);
                let hover = match mpos {
                    Some((mx, my)) => ui::layout::hit(mx, my, app.count),
                    None => ui::Hit::None,
                };
                ui::draw_setup(fb, W, H, app.count, &app.kinds, app.sel, app.lang, hover, app.time, app.net.client.is_some());
                if app.net.screen == NetScreen::Menu {
                    let nh = mpos.map(|(mx, my)| ui::net_menu_hit(mx, my, W, H)).unwrap_or(ui::NetHit::None);
                    let view = ui::NetMenuView {
                        addr: &app.net.addr,
                        port: &app.net.port,
                        name: &app.net.name,
                        game: &app.net.game,
                        focus: app.net.focus,
                        status: &app.net.status,
                        status_err: app.net.status_err,
                        connecting: app.net.connecting,
                        connected: app.net.connected,
                        games: &app.net.games,
                        rules: rules_menu_rules(app),
                        show_server_btn: addr_is_loopback(app),
                        hover: nh,
                    };
                    ui::draw_net_menu(fb, W, H, &view, app.time);
                }
                if app.net.screen == NetScreen::Panel {
                    let pv = net_panel_view(&app);
                    let hov = mpos.and_then(|(mx, my)| ui::net_panel_hit(mx, my, &pv, W, H));
                    ui::draw_net_panel(fb, W, H, &pv, hov, app.time);
                }
                if let Some(pt) = app.net.popup_text() {
                    let view = ui::NetPopupView { title: pt.title, line1: &pt.l1, line2: &pt.l2, line3: pt.l3.clone(), buttons: pt.buttons, btn0: pt.b0, btn1: pt.b1 };
                    let hov = mpos.and_then(|(mx, my)| ui::net_popup_hit(mx, my, W, H));
                    ui::draw_net_popup(fb, W, H, &view, hov, app.time);
                }
                if shoutbox_visible(&app) {
                    ui::draw_shoutbox(fb, W, H, &app.net.chat, &app.net.chat_input, app.net.chat_focus, app.time, 0);
                }
                if app.rules_menu {
                    // modal house-rules card on top of the start menu / lobby
                    // (drawn AFTER its hit test so hover lights up the row)
                    let rr = rules_menu_rules(&app);
                    let ih = mpos.map(|(mx, my)| ui::ig::hit(mx, my, &rules_menu_hitctx(&app, app.net.screen == NetScreen::Panel))).unwrap_or(IHit::None);
                    ui::draw_rules_menu(fb, W, H, &rr, ih, app.time);
                }
                if app.net.dir_menu {
                    // PUBLIC SERVERS overlay, topmost
                    let dh = mpos.map(|(mx, my)| ui::dir_menu_hit(mx, my, W, H)).unwrap_or(ui::DirHit::None);
                    ui::draw_dir_menu(fb, W, H, &app.net.dir_servers, &app.net.dir_status, dh, app.time);
                }
                if app.net.srv_menu {
                    // SERVER (host settings) overlay, topmost; loopback only
                    let sh = mpos.map(|(mx, my)| ui::srv_menu_hit(mx, my, W, H, app.net.srv_confirm))
                        .unwrap_or(ui::SrvHit::None);
                    let view = ui::SrvView {
                        has_info: app.net.srv_info.is_some(),
                        advertising: app.net.srv_info.as_ref().map(|i| i.advertising).unwrap_or(false),
                        external_ip: app.net.srv_info.as_ref().map(|i| i.external_ip.clone()).unwrap_or_default(),
                        external_port: app.net.srv_info.as_ref().map(|i| i.external_port).unwrap_or(0),
                        lan_ip: app.net.srv_info.as_ref().map(|i| i.lan_ip.clone()).unwrap_or_default(),
                        status: app.net.srv_info.as_ref().map(|i| i.status.clone()).unwrap_or_default(),
                        has_key: app.net.srv_info.as_ref().map(|i| i.has_key).unwrap_or(false),
                        ip_field: app.net.srv_ip.clone(),
                        port_field: app.net.srv_port.clone(),
                        focus: app.net.srv_focus,
                        err: app.net.srv_err.clone(),
                        note: app.net.srv_note.clone(),
                        detecting: app.net.srv_detecting,
                        confirm: app.net.srv_confirm,
                    };
                    ui::draw_srv_menu(fb, W, H, &view, sh, app.time);
                }
            }
            Some(g) => {
                scene::set_lang(g.language);
                scene::set_time(app.time);
                scene::build_scene_at(scene, g, moving);
                let mut target = [0.0_f32, 0.1, 0.0];
                let mut dist = app.cam_dist;
                if let Some((_, x, z)) = app.last_move {
                    let f = app.focus * 0.85;
                    target = [x * f, 0.15, z * f];
                    dist = app.cam_dist + (9.5 - app.cam_dist) * app.focus;
                }
                let cam = Camera::orbit(target, dist, app.cam_elev, app.cam_azim);
                render::render(fb, zbuf, &cam, &scene, scene::board_textures(), W, H);
                render::post_aa(fb, W, H);
                ui::draw_board_labels(fb, W, H, g, &cam, moving);

                // hit state for the UI (computed above for clicks; recompute
                // for hover highlighting - same function, same result)
                let (buy_showing, end_show, mort_rows, game_over, trade_rows, auc_showing) = {
                    let my_seat_turn = !app.net.net_active || g.current == app.net.seat;
                    let human_buy = buy_card_up(&app);
                    let end_show = g.phase == Phase::Roll && g.awaiting_end && !g.cur().is_ai()
                        && my_seat_turn && !anim_active;
                    let tgt = app.trade.target.min(g.players.len() - 1);
                    let tr = if app.trade.open {
                        g.player_props(g.current).len().max(g.player_props(tgt).len())
                    } else { 0 };
                    let auc_showing = g.phase == Phase::Auction;
                    (human_buy && g.buy_space.is_some(), end_show, g.player_props(g.current).len(),
                     g.phase == Phase::GameOver, tr, auc_showing)
                };
                // same roll-pill state as the click handler (shared fn, same inputs)
                let roll_prompt = roll_prompt_state(app, anim_active, buy_showing);
                let hctx = ui::HitCtx {
                bld: app.build_menu,
                bld_rows: app.game.as_ref().map(|g| g.build_menu_spaces(g.current).len()).unwrap_or(0),
                    w: W, h: H, buy: buy_showing, buy_rect: ui::ig::buy_slot(W, H), end: end_show, mort: app.mort_menu,
                    mort_rows, opt_open: app.opt_open, game_over,
                    trade: app.trade.open, trade_await: app.trade.await_resp, trade_rows,
                    debt_banner: debt_menu,
                    net_popup: app.net.popup.is_some(),
                    net_panel: app.net.screen == NetScreen::Panel,
                    rules_menu: app.rules_menu,
                    auc: auc_showing,
                    // hover highlight uses the same roll-pill state as the click
                    // handler computed above (the prompt is only hidden for the
                    // animation / buy / trade / popup cases the draw code checks)
                    roll_pill: roll_prompt.is_roll,
                    roll_text: roll_prompt.text.clone(),
                    deed_rects: app.game.as_ref().map(|g| {
                        let owner = app.deed_view.unwrap_or(g.current).min(g.players.len() - 1);
                        let layout = ui::deed_panel_layout(g, owner, W, H);
                        layout.cards.iter().map(|r| (r.x, r.y, r.w, r.h, r.space)).collect()
                    }).unwrap_or_default(),
                    player_cards: app.game.as_ref().map(|g| {
                        let owner = app.deed_view.unwrap_or(g.current).min(g.players.len() - 1);
                        ui::player_card_rects(g, owner, W, H)
                    }).unwrap_or_default(),
                    inspect_rect: if app.deed_inspect.is_some() {
                        Some(ui::deed_inspect_rect(W, H))
                    } else {
                        None
                    },
                    // see the click-handler site: buttons only with no modal
                    // menu up and the actor is this client
                    inspect_actions: app.deed_inspect.is_some() && !modal && actor_is_me(app),
                    np_host: app.net.host,
                    np_started: app.net.started,
                    np_active: app.net.net_active,
                    np_humans: ui::lobby_humans(&app.net.lobby),
                };
                let ihit = match mpos {
                    Some((mx, my)) => ui::ig::hit(mx, my, &hctx),
                    None => IHit::None,
                };

                // prompt pill: hidden while walking, buy popup or trade menu is up
                let my_turn_net = !app.net.net_active || g.current == app.net.seat;
                let prompt = if anim_active || buy_showing || app.trade.open || app.net.popup.is_some() {
                    String::new()
                } else if app.toss_t > 0.0 {
                    app.toss_note.clone()
                } else if g.phase == Phase::Auction {
                    if auc_my_turn(&app) {
                        "AUCTION:  BID [B]/[N]  OR  PASS OUT [P]".to_string()
                    } else {
                        let t = g.auction.as_ref().map(|a| a.turn).unwrap_or(0);
                        format!("AUCTION RUNNING - {} IS BIDDING...", g.players[t].name)
                    }
                } else if app.trade.await_resp && app.net.net_active {
                    "TRADE OFFER SENT  -  PRESS T TO WITHDRAW".to_string()
                } else if app.net.net_active && !my_turn_net {
                    if g.cur().is_ai() { "COMPUTER IS THINKING...".to_string() }
                    else { format!("WAITING FOR {}...", g.players[g.current].name) }
                } else {
                    prompt_for(g, my_turn_net)
                };
                let debt_me = g.phase == Phase::Debt && g.debt.as_ref().map(|d| {
                    if app.net.net_active { d.p == app.net.seat }
                    else { g.players[d.p].kind == Kind::Human }
                }).unwrap_or(false);
                ui::draw_game_ui(fb, W, H, g, &prompt, my_turn_net, ihit, app.time, shoutbox_visible(&app), buy_showing,
                    auc_showing && auc_my_turn(&app), app.deed_view, debt_me);
                if let Some((space, until)) = app.deed_pop {
                    if app.time < until {
                        ui::draw_deed_popup(fb, W, H, g, space);
                    }
                }
                // left-side inspect popup: shown when a deed card is clicked;
                // with the MORTGAGE/CLOSE buttons when the viewer may act
                if let Some(space) = app.deed_inspect {
                    let act = hctx.inspect_actions;
                    ui::draw_deed_popup_at(fb, W, H, g, space, ui::deed_inspect_rect(W, H), act, ihit);
                }
                ui::draw_options_pill(fb, W, H, app.opt_open, ihit);
                if app.opt_open {
                    ui::draw_options_menu(fb, W, H,
                        &ui::OptState {
                            lang: app.lang.name(),
                            spin: app.cam_auto,
                            net: if app.net.net_active { "IN GAME" } else if app.net.client.is_some() { "CONNECTED" } else { "OFF" },
                        }, ihit);
                }
                if app.mort_menu {
                    ui::draw_mortgage_panel(fb, W, H, g, menu_actor(&app), app.mort_sel, ihit);
                }
                // the build menu is its own modal - it must NOT hide inside
                // the mortgage menu, or it never shows on its own (network
                // games hit this because the mortgage menu never opens there)
                if app.build_menu {
                    if let Some(g) = app.game.as_ref() {
                        ui::draw_build_menu(fb, W, H, g, menu_actor(&app), ihit, app.bld_scroll);
                    }
                }
                if app.trade.open {
                    let tgt = app.trade.target.min(g.players.len() - 1);
                    let actor = menu_actor(&app);
                    let your = g.player_props(actor);
                    let theirs = g.player_props(tgt);
                    ui::draw_trade_menu(fb, W, H, g, &ui::TradeView {
                        your_props: &your,
                        their_props: &theirs,
                        give: &app.trade.give,
                        get: &app.trade.get,
                        cash_out: app.trade.cash_out,
                        cash_in: app.trade.cash_in,
                        give_jail: app.trade.give_jail,
                        get_jail: app.trade.get_jail,
                        your_jail: g.jail_cards(actor) as u32,
                        their_jail: g.jail_cards(tgt) as u32,
                        your_name: &g.players[actor].name,
                        their_name: &g.players[tgt].name,
                        your_color: g.players[actor].color,
                        their_color: g.players[tgt].color,
                        await_resp: app.trade.await_resp,
                        cur: g.language.cur(),
                        give_scroll: app.trade.give_scroll,
                        get_scroll: app.trade.get_scroll,
                    }, ihit, app.time);
                }
                if app.net.screen == NetScreen::Panel {
                    let pv = net_panel_view(&app);
                    let hov = match ihit { IHit::NetPanel(a) => Some(a), _ => None };
                    ui::draw_net_panel(fb, W, H, &pv, hov, app.time);
                }
                // "network waiting" strip: a local game runs while the
                // lobby waits for the other players
                // (hidden while the buy card is up: both live in the top band)
                if !app.net.net_active && app.net.connected && !app.net.lobby.is_empty() && !app.net.started && !buy_showing {
                    let line = net_waiting_line(&app);
                    ui::draw_net_strip(fb, W, H, &line, app.time);
                }
                if shoutbox_visible(&app) {
                    let shout_shift = if buy_card_up(&app) || auc_up(&app) { ui::ig::BUY_CARD_H + 8 } else { 0 };
                    ui::draw_shoutbox(fb, W, H, &app.net.chat, &app.net.chat_input, app.net.chat_focus, app.time, shout_shift);
                }
                if let Some(pt) = app.net.popup_text() {
                    let view = ui::NetPopupView { title: pt.title, line1: &pt.l1, line2: &pt.l2, line3: pt.l3.clone(), buttons: pt.buttons, btn0: pt.b0, btn1: pt.b1 };
                    let hov = match ihit { IHit::NetPopup(a) => Some(a), _ => None };
                    ui::draw_net_popup(fb, W, H, &view, hov, app.time);
                }
                if g.phase == Phase::GameOver {
                    ui::draw_game_over(fb, W, H, g, ihit);
                }
            }
        }

}
