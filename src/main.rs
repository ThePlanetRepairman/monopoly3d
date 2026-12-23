// The engine, renderer and UI live in the shared library so the browser
// client (webclient/) can reuse the exact same code compiled to wasm32.
use monopoly3d_lib::{boardtex, game, netcommon, png, protocol, render, scene, ui};

use game::{BOARD, Auction, FreeParkingRule, Game, Kind, Language, Phase, Rules};
use minifb::{Key, KeyRepeat, MouseMode, Window, WindowOptions};
use render::{Camera, Scene};
use ui::IHit;
use netcommon::{FirstCmd, NetClient, NetCmd, NetEvent, parse_server_addr};
use protocol::GameInfo;

const W: usize = 1280;
const H: usize = 800;

/// How long the token must have stood on the property before the BUY card
/// pops up, so it never appears while the pawn is still hopping over.
const BUY_POPUP_DELAY: f32 = 0.35;

/// Token walk animation: the pawn hops along `path` (tile indices, first =
/// start tile, last = landing tile). Game state already holds the final
/// position; the scene draws this pawn at the interpolated spot instead.
struct MoveAnim {
    pi: usize,
    path: Vec<usize>,
    step_dur: f32,
    t: f32,
}

fn snap_positions(g: &Game) -> [usize; 4] {
    let mut v = [0usize; 4];
    for (i, p) in g.players.iter().enumerate() { v[i] = p.pos; }
    v
}

/// The FOR SALE card's visibility gate. Shared by the layout (docking +
/// shoutbox shift) and the hit test, so clicks land where the card is
/// actually drawn. Same conditions as the buy_showing tuple in both paths.
fn buy_card_up(app: &App) -> bool {
    let Some(g) = app.game.as_ref() else { return false };
    let my_seat_turn = !app.net.net_active || g.current == app.net.seat;
    g.phase == Phase::Buy && g.buy_space.is_some() && !g.cur().is_ai()
        && my_seat_turn && app.anim.is_none() && app.buy_wait >= BUY_POPUP_DELAY
}

/// An auction is running: the auction card docks where the FOR SALE card
/// docks, so the shoutbox shifts up the same way.
fn auc_up(app: &App) -> bool {
    app.game.as_ref().map(|g| g.phase == Phase::Auction).unwrap_or(false)
}

/// May the local player act in the running auction?
fn auc_my_turn(app: &App) -> bool {
    let Some(g) = app.game.as_ref() else { return false };
    let Some(a) = g.auction.as_ref() else { return false };
    if app.net.net_active { a.turn == app.net.seat } else { g.players[a.turn].kind == Kind::Human }
}

/// Bid amount for a +step button: open at the step, otherwise raise over it.
fn auc_bid_amount(g: &Game, step: u32) -> u32 {
    let base = g.auction.as_ref().map(|a| a.high_bid).unwrap_or(0);
    if base == 0 { step } else { base + step }
}

/// One auction intention: sent to the server in net games, applied to the
/// local game otherwise. The server / engine re-validates everything.
fn auc_act(app: &mut App, amount: Option<u32>) {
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
fn escape_press(app: &mut App) -> bool {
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
fn net_waiting_line(app: &App) -> String {
    let rc = app.net.ready_count();
    if rc >= app.net.max_players {
        format!("NETWORK: '{}' - ALL PLAYERS READY", app.net.room)
    } else {
        format!("NETWORK: '{}' - WAITING FOR PLAYERS ({}/{})", app.net.room, rc, app.net.max_players)
    }
}

/// Park a running local game into the save slot and open the lobby panel.
/// The network connection is kept alive (strip click + Escape use this).
fn park_local_for_net(app: &mut App) {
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
fn net_keep_saved(app: &mut App) {
    app.net.popup = None;
    app.resume_prompt_t = app.time;
}

/// Cycle the free-parking house rule: tax pot -> bank bonus -> official.
fn cycle_fp(r: FreeParkingRule) -> FreeParkingRule {
    match r {
        FreeParkingRule::TaxPot => FreeParkingRule::BankBonus,
        FreeParkingRule::BankBonus => FreeParkingRule::Official,
        FreeParkingRule::Official => FreeParkingRule::TaxPot,
    }
}

/// Flip one house-rule toggle. In a joined net lobby the room's rules are
/// server-authoritative: ask the server, it broadcasts the new lobby to
/// everybody. Otherwise the toggle edits the local start-menu rules.
fn toggle_rules(app: &mut App, row: usize) {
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
fn note_toss(app: &mut App) {
    let Some(g) = app.game.as_ref() else { return };
    if g.turn_no != 0 { return; }
    if let Some(line) = g.log.iter().rev().find(|l| l.ends_with("TAKES THE FIRST TURN!")) {
        app.toss_note = line.clone();
        app.toss_t = 4.5;
    }
}

/// Compare positions before/after a game action and build a walk animation
/// for whoever moved. Teleports (big card jumps, straight-to-jail) skip it.
fn make_anim(g: &Game, before: &[usize; 4]) -> Option<MoveAnim> {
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

struct App {
    count: usize,
    kinds: [Kind; 4],
    sel: usize,
    lang: Language,
    game: Option<Game>,
    preview: Game,
    cam_azim: f32,
    cam_elev: f32,
    cam_dist: f32,
    cam_auto: bool,
    focus: f32,
    last_move: Option<(usize, f32, f32)>,
    ai_timer: f32,
    time: f32,
    build_cycle: usize,

    mort_menu: bool,
    build_menu: bool,
    mort_sel: usize,
    opt_open: bool,
    /// House rules for LOCAL games (set via the RULES button / menu).
    /// Network games take their rules from the server room instead.
    rules: Rules,
    /// House-rules menu open (local start menu or net lobby).
    rules_menu: bool,
    trade: TradeState,
    net: NetState,
    /// A local game paused because the network game took over.
    local_saved: Option<Game>,
    /// app.time of the last resume-popup offer/dismiss (re-offer cooldown)
    resume_prompt_t: f32,
    keyq: KeyChars,
    anim: Option<MoveAnim>,
    /// Seconds the current player has stood on a buyable property with the
    /// walk finished; the BUY card only appears once this reaches
    /// BUY_POPUP_DELAY (reset to 0 while walking or when not buyable).
    buy_wait: f32,
    /// opening-toss announcement shown as a top pill at game start
    toss_note: String,
    toss_t: f32,
    quit: bool,
}

/// Collects typed characters from minifb's event callback, so typing in the
/// network menu no longer depends on the frame rate (fast taps between slow
/// frames used to be dropped by the polled key path).
#[derive(Clone, Default)]
struct KeyChars(std::sync::Arc<std::sync::Mutex<Vec<char>>>);

impl minifb::InputCallback for KeyChars {
    fn add_char(&mut self, uni_char: u32) {
        if let Some(c) = char::from_u32(uni_char) {
            if let Ok(mut v) = self.0.lock() {
                if v.len() < 128 { v.push(c); }
            }
        }
    }
}

/// Read the system clipboard with whichever tool is installed.
fn clipboard_read() -> Option<String> {
    let attempts: [&[&str]; 3] = [
        &["wl-paste", "--no-newline"],
        &["xclip", "-selection", "clipboard", "-o"],
        &["xsel", "--clipboard", "--output"],
    ];
    for args in attempts {
        if let Ok(out) = std::process::Command::new(args[0]).args(&args[1..]).output() {
            if out.status.success() {
                let t: String = String::from_utf8_lossy(&out.stdout)
                    .chars().filter(|c| !c.is_control())
                    .collect();
                let t = t.trim().to_string();
                if !t.is_empty() { return Some(t); }
            }
        }
    }
    None
}

fn net_field_limit(f: usize) -> usize { match f { 0 => 64, 1 => 5, 2 => 16, _ => 24 } }

fn net_field_ok(f: usize) -> fn(char) -> bool {
    match f {
        0 => |c: char| c.is_ascii_graphic() && c != ' ',
        1 => |c: char| c.is_ascii_digit(),
        2 => |c: char| c.is_ascii_alphanumeric() || c == ' ' || c == '-',
        _ => |c: char| c.is_ascii_alphanumeric() || c == ' ' || c == '.',
    }
}

fn net_field_mut<'a>(app: &'a mut App, f: usize) -> &'a mut String {
    match f {
        0 => &mut app.net.addr,
        1 => &mut app.net.port,
        2 => &mut app.net.name,
        _ => &mut app.net.game,
    }
}

/// State of the trade menu (opened with T during your turn).
struct TradeState {
    open: bool,
    await_resp: bool,   // waiting for the human partner to answer Y/N
    target: usize,      // trade partner index
    give: Vec<usize>,   // spaces you offer
    get: Vec<usize>,    // spaces you request
    cash_out: u32,      // cash you add
    cash_in: u32,       // cash partner adds
}

impl TradeState {
    fn fresh() -> TradeState {
        TradeState { open: false, await_resp: false, target: 0, give: Vec::new(), get: Vec::new(), cash_out: 0, cash_in: 0 }
    }
}

fn trade_clear(app: &mut App) {
    app.trade = TradeState::fresh();
}

/// Clear the current offer and pick the first living opponent as partner.
fn trade_reset(app: &mut App) {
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

fn trade_cycle_target(app: &mut App, dir: i32) {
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
fn open_trade_menu(app: &mut App) {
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
fn offer_summary(spaces: &[usize], cash: u32) -> String {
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
fn trade_propose(app: &mut App) {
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
fn trade_finish(app: &mut App, accept: bool) {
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
enum NetScreen { Off, Menu, Panel }

enum NetPopup {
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
struct PopupText {
    title: &'static str,
    l1: String,
    l2: String,
    /// optional third detail line (trade offers: the "wants" list)
    l3: Option<String>,
    buttons: bool,
    b0: &'static str,
    b1: &'static str,
}

struct NetState {
    screen: NetScreen,
    // form fields (network menu)
    addr: String,
    port: String,
    name: String,
    game: String,
    focus: Option<usize>,
    max_players: usize,
    /// House rules in force for the hosted/joined room (server-authoritative).
    rules: Rules,
    // connection
    client: Option<NetClient>,
    connecting: bool,
    connected: bool,
    games: Vec<GameInfo>,
    last_list: f32,
    status: String,
    status_err: bool,
    disc_expected: bool,
    last_ping: f32,
    // session
    room: String,
    seat: usize,
    host: bool,
    host_seat: usize,
    started: bool,
    net_active: bool,
    lobby: Vec<Option<String>>,
    prev_lobby: Vec<Option<String>>,
    known_seats: usize,
    /// Per-seat ready flags, parallel to lobby seats (from the server).
    ready: Vec<bool>,
    popup: Option<NetPopup>,
    /// A trade offer that arrived while another popup was up; shown next.
    offer_wait: Option<NetPopup>,
    pending_state: Option<Game>,
    // ---- shoutbox ----
    /// (name, message) pairs, oldest first, capped.
    chat: Vec<(String, String)>,
    /// Box visible? Toggled with C; hidden state persists for the session.
    chat_open: bool,
    /// Currently typing into the box?
    chat_focus: bool,
    chat_input: String,
}

impl NetState {
    fn fresh() -> NetState {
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
    fn ready_count(&self) -> usize {
        (0..self.max_players).filter(|&i| {
            self.lobby.get(i).map_or(false, |s| s.is_some())
                && self.ready.get(i).copied().unwrap_or(false)
        }).count()
    }

    fn popup_text(&self) -> Option<PopupText> {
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

fn default_name() -> String {
    // deliberately generic: never derive a name from the OS user account
    "Player-name".to_string()
}

fn net_send(app: &mut App, cmd: NetCmd) {
    if let Some(c) = app.net.client.as_ref() { c.send(cmd); }
}

/// The shoutbox is shown whenever connected to a server (menu, lobby or
/// in a game) unless the player hid it with C.
fn shoutbox_visible(app: &App) -> bool {
    app.net.chat_open && (app.net.connected || !app.net.room.is_empty())
}

/// Shoutbox typing: drains the key queue into the input line, Backspace
/// edits, Enter sends. Seated players chat under their seat name (the name
/// field is ignored for them - the server enforces that); browsers must
/// have a name set - no name, no chat.
fn chat_type(app: &mut App, window: &Window) {
    let chars: Vec<char> = std::mem::take(&mut *app.keyq.0.lock().unwrap());
    for c in chars {
        if (c.is_ascii_graphic() || c == ' ') && app.net.chat_input.chars().count() < 96 {
            app.net.chat_input.push(c);
        }
    }
    if window.get_keys_pressed(KeyRepeat::No).contains(&Key::Backspace) {
        app.net.chat_input.pop();
    }
    if window.is_key_pressed(Key::Enter, KeyRepeat::No) {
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

fn net_panel_view(app: &App) -> ui::NetPanelView<'_> {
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
fn rules_menu_hitctx(app: &App, panel: bool) -> ui::HitCtx {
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
fn rules_menu_rules(app: &App) -> Rules {
    if app.net.connected && !app.net.room.is_empty() && !app.net.net_active {
        app.net.rules.clone()
    } else {
        app.rules.clone()
    }
}

fn net_panel_action(app: &mut App, a: ui::NetPanelAction) {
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
fn net_resume_saved(app: &mut App) {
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



fn net_enter_game(app: &mut App) {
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
fn net_connect(app: &mut App) {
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

fn net_player_name(app: &App) -> String {
    net_player_name_of(&app.net)
}

fn net_player_name_of(n: &NetState) -> String {
    let mut name = n.name.trim().to_string();
    if name.is_empty() { name = default_name(); }
    name
}

fn net_host_game(app: &mut App) {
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

fn net_join_game(app: &mut App) {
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
fn net_try_autostart(app: &mut App) {
    let enter = {
        let n = &app.net;
        n.started && !n.net_active && n.pending_state.is_some()
    };
    if !enter {
        return;
    }
    net_enter_game(app);
}

fn net_disconnect(app: &mut App) {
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

fn net_event(app: &mut App, ev: NetEvent) {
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

fn net_poll(app: &mut App) {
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

fn prompt_for(g: &Game, my_turn: bool) -> String {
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
fn build_pick(g: &Game, cycle: &mut usize) -> Option<usize> {
    let p = g.current;
    let mut spots: Vec<usize> = (0..40).filter(|&i| g.can_build(p, i)).collect();
    if spots.is_empty() { return None; }
    spots.sort_by_key(|&i| (g.houses[i], i));
    let pick = spots[*cycle % spots.len()];
    *cycle += 1;
    Some(pick)
}

fn human_build(app: &mut App) {
    if let Some(g) = app.game.as_mut() {
        let p = g.current;
        match build_pick(g, &mut app.build_cycle) {
            None => g.log("NOTHING TO BUILD (NEED A COMPLETE COLOR GROUP)".to_string()),
            Some(pick) => {
                let cost = game::BOARD[pick].house_cost;
                if g.players[p].cash < cost {
                    g.log(format!("NOT ENOUGH CASH TO BUILD ($/{}/{})", g.players[p].cash, cost));
                } else {
                    g.build_house(p, pick);
                }
            }
        }
    }
}

fn to_rgb(fb: &[u32]) -> Vec<u8> {
    let mut rgbv = vec![0u8; fb.len() * 3];
    for (i, &px) in fb.iter().enumerate() {
        rgbv[i * 3] = (px >> 16) as u8;
        rgbv[i * 3 + 1] = (px >> 8) as u8;
        rgbv[i * 3 + 2] = px as u8;
    }
    rgbv
}

/// Render the three network screens (menu / lobby panel / join popup) to PNGs
/// so the UI can be checked without a live server.
fn net_shots(prefix: &str) {
    let preview = Game::new([Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 4, 97531);
    let mut scene = Scene::new();
    scene::build_scene(&mut scene, &preview);
    let cam = Camera::orbit([0.0, 0.0, 0.0], 16.0, 48.0, 30.0);
    let kinds = [Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai];
    let mut names: Vec<String> = Vec::new();

    // 1) network menu over the setup screen
    {
        let mut fb = vec![0u32; W * H];
        let mut zbuf = vec![f32::MAX; W * H];
        render::render(&mut fb, &mut zbuf, &cam, &scene, scene::board_textures(), W, H);
        ui::draw_setup(&mut fb, W, H, 4, &kinds, 0, Language::default(), ui::Hit::None, 0.35, false);
        let games = [
            GameInfo { name: "Friday Night".into(), players: 2, max_players: 4, host: Some("ANNA".into()), started: false },
            GameInfo { name: "Office Rivalry".into(), players: 1, max_players: 2, host: Some("KO".into()), started: true },
        ];
        let view = ui::NetMenuView {
            addr: "192.168.1.50",
            port: "7777",
            name: "Player-name",
            game: "",
            focus: Some(0),
            status: "CONNECTED - 2 GAME(S) ON THIS SERVER",
            status_err: false,
            connecting: false,
            connected: true,
            games: &games,
            hover: ui::NetHit::Game(0),
        };
        ui::draw_net_menu(&mut fb, W, H, &view, 0.35);
        png::write_png(&format!("{}_menu.png", prefix), W, H, &to_rgb(&fb));
    }
    // 2) lobby panel (host, two players in)
    {
        let mut fb = vec![0u32; W * H];
        let mut zbuf = vec![f32::MAX; W * H];
        render::render(&mut fb, &mut zbuf, &cam, &scene, scene::board_textures(), W, H);
        ui::draw_setup(&mut fb, W, H, 4, &kinds, 0, Language::default(), ui::Hit::None, 0.35, true);
        names.push("Player-name".to_string());
        names.push("ANNA".to_string());
        let lobby = [Some(names[0].clone()), Some(names[1].clone()), None, None];
        let ready = [false, true, false, false];
        let view = ui::NetPanelView {
            room: "Friday Night",
            seat: 0,
            host_seat: 0,
            host: true,
            started: false,
            max_players: 3,
            net_active: false,
            status: "WAITING FOR PLAYERS - YOU CAN PLAY A LOCAL GAME",
            status_err: false,
            lobby: &lobby,
            ready: &ready,
            rules: Rules::default(),
        };
        ui::draw_net_panel(&mut fb, W, H, &view, Some(ui::NetPanelAction::Start), 0.35);
        png::write_png(&format!("{}_panel.png", prefix), W, H, &to_rgb(&fb));
    }
    // 3) join popup over the setup screen
    {
        let mut fb = vec![0u32; W * H];
        let mut zbuf = vec![f32::MAX; W * H];
        render::render(&mut fb, &mut zbuf, &cam, &scene, scene::board_textures(), W, H);
        ui::draw_setup(&mut fb, W, H, 4, &kinds, 0, Language::default(), ui::Hit::None, 0.35, true);
        let view = ui::NetPopupView {
            title: "PLAYERS READY",
            line1: "ANNA JOINED THE LOBBY",
            line2: "2/4 PLAYERS - READY TO PLAY?",
            line3: None,
            buttons: true,
            btn0: "JOIN NETWORK GAME",
            btn1: "NOT NOW",
        };
        ui::draw_net_popup(&mut fb, W, H, &view, Some(ui::NetPopupAction::Join), 0.35);
        png::write_png(&format!("{}_popup.png", prefix), W, H, &to_rgb(&fb));
    }
    // 4) waiting popup: host pressed START, lobby not full yet
    {
        let mut fb = vec![0u32; W * H];
        let mut zbuf = vec![f32::MAX; W * H];
        render::render(&mut fb, &mut zbuf, &cam, &scene, scene::board_textures(), W, H);
        ui::draw_setup(&mut fb, W, H, 4, &kinds, 0, Language::default(), ui::Hit::None, 0.35, true);
        let view = ui::NetPopupView {
            title: "WAITING",
            line1: "WAITING FOR OTHER PLAYERS TO BE READY",
            line2: "2/3 PLAYERS READY  -  YOU CAN PLAY A LOCAL GAME",
            line3: None,
            buttons: false,
            btn0: "",
            btn1: "",
        };
        ui::draw_net_popup(&mut fb, W, H, &view, None, 0.35);
        png::write_png(&format!("{}_waiting.png", prefix), W, H, &to_rgb(&fb));
    }
    // 5) local game with the network-waiting strip on top
    {
        let mut g = Game::new([Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 3, 4242);
        for _ in 0..12 { g.ai_next_action(); }
        let mut scene2 = Scene::new();
        scene::set_lang(g.language);
        scene::build_scene(&mut scene2, &g);
        let cam2 = Camera::orbit([0.0, 0.0, 0.0], 15.0, 42.0, 24.0);
        let mut fb = vec![0u32; W * H];
        let mut zbuf = vec![f32::MAX; W * H];
        render::render(&mut fb, &mut zbuf, &cam2, &scene2, scene::board_textures(), W, H);
        ui::draw_board_labels(&mut fb, W, H, &g, &cam2, None);
        let prompt = prompt_for(&g, true);
        ui::draw_game_ui(&mut fb, W, H, &g, &prompt, true, IHit::None, 0.0, false, true, false);
        ui::draw_net_strip(&mut fb, W, H, "NETWORK: 'FRIDAY NIGHT' - WAITING FOR PLAYERS (2/3)", 0.35);
        png::write_png(&format!("{}_strip.png", prefix), W, H, &to_rgb(&fb));
    }
    println!("wrote {}_menu.png, {}_panel.png, {}_popup.png, {}_waiting.png, {}_strip.png", prefix, prefix, prefix, prefix, prefix);
}

fn screenshot_menu(path: &str) {
    let preview = Game::new([Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 4, 97531);
    let mut scene = Scene::new();
    scene::build_scene(&mut scene, &preview);
    let cam = Camera::orbit([0.0, 0.0, 0.0], 16.0, 48.0, 30.0);
    let mut fb = vec![0u32; W * H];
    let mut zbuf = vec![f32::MAX; W * H];
    render::render(&mut fb, &mut zbuf, &cam, &scene, scene::board_textures(), W, H);
    ui::draw_setup(&mut fb, W, H, 4, &[Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 0, Language::default(), ui::Hit::None, 0.0, false);
    png::write_png(path, W, H, &to_rgb(&fb));
    println!("wrote {}", path);
}

fn tokens_shot(path: &str) {
    let kinds = [Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai];
    let mut g = Game::new(kinds, 4, 99);
    // positions + camera can be overridden for geometry checks:
    // MONO_POS=1,15,23,37  MONO_CAM=x,y,z,dist,elev,azim
    let pos: Vec<usize> = std::env::var("MONO_POS").ok()
        .map(|s| s.split(',').filter_map(|p| p.trim().parse().ok()).collect())
        .unwrap_or_else(|| vec![1, 3, 5, 7]);
    for (i, pl) in g.players.iter_mut().enumerate() {
        pl.pos = pos[i % pos.len()];
    }
    let mut scene = Scene::new();
    scene::build_scene(&mut scene, &g);
    // close low camera looking at the bottom edge from outside (default)
    let cam = match std::env::var("MONO_CAM") {
        Ok(s) => {
            let v: Vec<f32> = s.split(',').filter_map(|p| p.trim().parse().ok()).collect();
            Camera::orbit([v[0], v[1], v[2]], v[3], v[4], v[5])
        }
        Err(_) => Camera::orbit([0.0, 0.4, 3.9], 7.0, 28.0, 15.0),
    };
    let mut fb = vec![0u32; W * H];
    let mut zbuf = vec![f32::MAX; W * H];
    render::render(&mut fb, &mut zbuf, &cam, &scene, scene::board_textures(), W, H);
    ui::draw_board_labels(&mut fb, W, H, &g, &cam, None);

    png::write_png(path, W, H, &to_rgb(&fb));
    println!("wrote {} {}x{}", path, W, H);
}

/// Dev tool: one frame with the BUILD / SELL menu up over a board that has
/// houses and a hotel - for UI layout work.
fn build_shot(path: &str) {
    let mut g = Game::new_lang([Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 4, 12345, Language::English);
    g.owner[1] = Some(0);
    g.owner[3] = Some(0);
    g.houses[1] = 2;
    g.houses[3] = 1;
    g.players[0].cash = 1200;
    g.current = 0;
    let mut scene = Scene::new();
    scene::set_lang(g.language);
    scene::build_scene(&mut scene, &g);
    let cam = Camera::orbit([0.0, 0.0, 0.0], 14.5, 42.0, 28.0);
    let mut fb = vec![0u32; W * H];
    let mut zbuf = vec![f32::MAX; W * H];
    render::render(&mut fb, &mut zbuf, &cam, &scene, scene::board_textures(), W, H);
    ui::draw_board_labels(&mut fb, W, H, &g, &cam, None);
    let prompt = prompt_for(&g, true);
    ui::draw_game_ui(&mut fb, W, H, &g, &prompt, true, IHit::None, 0.0, false, true, false);
    ui::draw_build_menu(&mut fb, W, H, &g, IHit::None);
    png::write_png(path, W, H, &to_rgb(&fb));
    println!("wrote {}", path);
}

fn screenshot(path: &str) {
    let kinds = [Kind::Ai, Kind::Ai, Kind::Ai, Kind::Ai];
    let lang = std::env::var("MONO_LANG").ok()
        .and_then(|s| match s.as_str() { "nl" => Some(Language::Dutch), "uk" => Some(Language::British), "de" => Some(Language::German), _ => Some(Language::English) })
        .unwrap_or_default();
    let mut g = Game::new_lang(kinds, 4, 12345, lang);
    // play a while so the board fills up
    let mut guard = 0;
    while g.phase != Phase::GameOver && g.turn_no < 45 && guard < 5000 {
        g.ai_next_action();
        guard += 1;
    }
    // give everyone some cash and build houses for a lively scene
    for pl in g.players.iter_mut() {
        pl.cash += 800;
    }
    for p in 0..g.players.len() {
        g.current = p;
        g.ai_build();
    }
    g.current = 0;

    let mut scene = Scene::new();
    scene::set_lang(g.language);
    scene::build_scene(&mut scene, &g);
    let cam = Camera::orbit([0.0, 0.0, 0.0], 14.5, 42.0, 28.0);
    let mut fb = vec![0u32; W * H];
    let mut zbuf = vec![f32::MAX; W * H];
    render::render(&mut fb, &mut zbuf, &cam, &scene, scene::board_textures(), W, H);
    ui::draw_board_labels(&mut fb, W, H, &g, &cam, None);
    let prompt = prompt_for(&g, true);
    ui::draw_game_ui(&mut fb, W, H, &g, &prompt, true, IHit::None, 0.0, false, true, false);

    png::write_png(path, W, H, &to_rgb(&fb));
    println!("wrote {}", path);
}

/// Dev tool: one frame of the game view with the BUY card up (pawn landed on
/// an unowned top-row property), rendered offscreen - for UI layout work.
fn screenshot_buy(path: &str) {
    let mut g = Game::new_lang([Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 4, 12345, Language::English);
    g.current = 0; // the opening toss may have picked an AI player
    g.phase = Phase::Buy;
    g.buy_space = Some(24);
    g.players[0].pos = 24;
    let mut scene = Scene::new();
    scene::set_lang(g.language);
    scene::build_scene(&mut scene, &g);
    // MONO_CAM=x,y,z,dist,elev,azim to shoot other camera angles (the zoomed
    // landing view and rotated views are what pushed the board under a
    // top-band card)
    let cam = match std::env::var("MONO_CAM") {
        Ok(s) => {
            let v: Vec<f32> = s.split(',').filter_map(|p| p.trim().parse().ok()).collect();
            Camera::orbit([v[0], v[1], v[2]], v[3], v[4], v[5])
        }
        Err(_) => Camera::orbit([0.0, 0.1, 0.0], 15.0, 42.0, 20.0),
    };
    let mut fb = vec![0u32; W * H];
    let mut zbuf = vec![f32::MAX; W * H];
    render::render(&mut fb, &mut zbuf, &cam, &scene, scene::board_textures(), W, H);
    ui::draw_board_labels(&mut fb, W, H, &g, &cam, None);
    ui::draw_game_ui(&mut fb, W, H, &g, "", true, IHit::None, 0.0, true, true, false);
    png::write_png(path, W, H, &to_rgb(&fb));
    println!("wrote {}", path);
}

/// Offscreen renders for the house-rules menu and the auction panel:
/// --rules-shot base.png writes base_menu.png / base_lobby.png /
/// base_auction.png next to the given path.
fn screenshot_rules(path: &str) {
    let kinds = [Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai];
    let cam = Camera::orbit([0.0, 0.0, 0.0], 15.0, 42.0, 24.0);
    let mut scene = Scene::new();
    let mut g = Game::new(kinds, 3, 4242);
    for _ in 0..12 { g.ai_next_action(); }
    scene::set_lang(g.language);
    scene::build_scene(&mut scene, &g);
    let prefix = path.trim_end_matches(".png");

    // 1) start menu with the house-rules menu open over it
    {
        let mut fb = vec![0u32; W * H];
        let mut zbuf = vec![f32::MAX; W * H];
        render::render(&mut fb, &mut zbuf, &cam, &scene, scene::board_textures(), W, H);
        ui::draw_setup(&mut fb, W, H, 3, &kinds, 0, g.language, ui::Hit::None, 0.35, true);
        ui::draw_rules_menu(&mut fb, W, H, &Rules::default(), IHit::None, 0.35);
        png::write_png(&format!("{}_menu.png", prefix), W, H, &to_rgb(&fb));
    }
    // 2) lobby panel with the RULES button and the live rules summary
    {
        let mut fb = vec![0u32; W * H];
        let mut zbuf = vec![f32::MAX; W * H];
        render::render(&mut fb, &mut zbuf, &cam, &scene, scene::board_textures(), W, H);
        ui::draw_setup(&mut fb, W, H, 3, &kinds, 0, g.language, ui::Hit::None, 0.35, true);
        let lobby = [Some("GUEST".to_string()), Some("ANNA".to_string()), None, None];
        let ready = [true, false, false, false];
        let rules = Rules { auctions: true, go_landing_bonus: true, unlimited_housing: false, allow_uneven_build: false, free_parking: FreeParkingRule::TaxPot };
        let view = ui::NetPanelView {
            room: "Friday Night", seat: 0, host_seat: 0, host: true, started: false,
            max_players: 3, net_active: false, status: "WAITING FOR PLAYERS", status_err: false,
            lobby: &lobby, ready: &ready, rules,
        };
        ui::draw_net_panel(&mut fb, W, H, &view, Some(ui::NetPanelAction::Rules), 0.35);
        png::write_png(&format!("{}_lobby.png", prefix), W, H, &to_rgb(&fb));
    }
    // 3) in-game: the auction card docked in the right panel
    {
        g.phase = Phase::Auction;
        g.auction = Some(Auction { space: 1, high_bid: 40, high_bidder: Some(1), turn: 0, out: vec![2] });
        let mut scene2 = Scene::new();
        scene::set_lang(g.language);
        scene::build_scene(&mut scene2, &g);
        let mut fb = vec![0u32; W * H];
        let mut zbuf = vec![f32::MAX; W * H];
        render::render(&mut fb, &mut zbuf, &cam, &scene2, scene::board_textures(), W, H);
        ui::draw_board_labels(&mut fb, W, H, &g, &cam, None);
        ui::draw_game_ui(&mut fb, W, H, &g, "", true, IHit::AucBid(10), 0.35, false, false, true);
        png::write_png(&format!("{}_auction.png", prefix), W, H, &to_rgb(&fb));
    }
    println!("wrote {}_menu.png / {}_lobby.png / {}_auction.png", prefix, prefix, prefix);
}

/// Dev tool: one frame of a freshly started game with the opening-toss
/// winner line surfaced as the top pill (what note_toss does at game start).
fn screenshot_toss(path: &str) {
    let lang = std::env::var("MONO_LANG").ok()
        .and_then(|s| match s.as_str() { "nl" => Some(Language::Dutch), "uk" => Some(Language::British), "de" => Some(Language::German), _ => Some(Language::English) })
        .unwrap_or_default();
    let mut g = Game::new_lang([Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 4, 4242, lang);
    // the toss winner line is exactly what note_toss picks up and shows
    let note = g.log.iter().rev()
        .find(|l| l.ends_with("TAKES THE FIRST TURN!"))
        .cloned().unwrap_or_default();
    let mut scene = Scene::new();
    scene::set_lang(g.language);
    scene::build_scene(&mut scene, &g);
    let cam = Camera::orbit([0.0, 0.0, 0.0], 14.5, 42.0, 28.0);
    let mut fb = vec![0u32; W * H];
    let mut zbuf = vec![f32::MAX; W * H];
    render::render(&mut fb, &mut zbuf, &cam, &scene, scene::board_textures(), W, H);
    ui::draw_board_labels(&mut fb, W, H, &g, &cam, None);
    ui::draw_game_ui(&mut fb, W, H, &g, &note, true, IHit::None, 0.0, true, true, false);
    png::write_png(path, W, H, &to_rgb(&fb));
    println!("wrote {} (pill: '{}')", path, note);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(pos) = args.iter().position(|a| a == "--build-shot") {
        let path = args.get(pos + 1).cloned().unwrap_or_else(|| "build_menu.png".to_string());
        build_shot(&path);
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--dump-board") {
        let path = args.get(pos + 1).cloned().unwrap_or_else(|| "board_preview.png".to_string());
        let (w, h, data) = boardtex::paint(186);
        let mut rgb = vec![0u8; w * h * 3];
        for (i, p) in data.iter().enumerate() {
            rgb[i * 3] = (p >> 16) as u8;
            rgb[i * 3 + 1] = (p >> 8) as u8;
            rgb[i * 3 + 2] = *p as u8;
        }
        png::write_png(&path, w, h, &rgb);
        println!("wrote {} {}x{}", path, w, h);
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--tokens-shot") {
        let path = args.get(pos + 1).cloned().unwrap_or_else(|| "tokens.png".to_string());
        tokens_shot(&path);
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--menu-screenshot") {
        let path = args.get(pos + 1).cloned().unwrap_or_else(|| "menu.png".to_string());
        screenshot_menu(&path);
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--netshots") {
        let prefix = args.get(pos + 1).cloned().unwrap_or_else(|| "net".to_string());
        net_shots(&prefix);
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--screenshot") {
        let path = args.get(pos + 1).cloned().unwrap_or_else(|| "monopoly.png".to_string());
        screenshot(&path);
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--buypopup-shot") {
        let path = args.get(pos + 1).cloned().unwrap_or_else(|| "buypopup.png".to_string());
        screenshot_buy(&path);
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--toss-shot") {
        let path = args.get(pos + 1).cloned().unwrap_or_else(|| "toss.png".to_string());
        screenshot_toss(&path);
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--rules-shot") {
        let path = args.get(pos + 1).cloned().unwrap_or_else(|| "rules.png".to_string());
        screenshot_rules(&path);
        return;
    }

    let mut app = App {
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
        focus: 0.0,
        last_move: None,
        ai_timer: 1.0,
        time: 0.0,
        build_cycle: 0,

        mort_menu: false,
        build_menu: false,
        mort_sel: 0,
        rules: Rules::default(),
        rules_menu: false,
        opt_open: false,
        trade: TradeState::fresh(),
        net: NetState::fresh(),
        local_saved: None,
        resume_prompt_t: 0.0,
        keyq: KeyChars::default(),
        anim: None,
        buy_wait: 0.0,
        toss_note: String::new(),
        toss_t: 0.0,
        quit: false,
    };

    let mut window = Window::new(
        "MONOPOLY 3D",
        W,
        H,
        WindowOptions {
            scale: minifb::Scale::X1,
            resize: false,
            ..Default::default()
        },
    )
    .expect("could not open window");
    window.set_target_fps(60);
    window.set_cursor_visibility(true);
    // event-level character feed: independent of frame rate
    window.set_input_callback(Box::new(app.keyq.clone()));

    let mut fb = vec![0u32; W * H];
    let mut zbuf = vec![f32::MAX; W * H];
    let mut scene = Scene::new();
    let mut last = std::time::Instant::now();
    let lang_order = [Language::English, Language::Dutch, Language::British, Language::German];

    while window.is_open() && !app.quit {
        let now = std::time::Instant::now();
        let dt = now.duration_since(last).as_secs_f32().min(0.1);
        last = now;
        app.time += dt;

        // ---------------- network events ----------------
        net_poll(&mut app);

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
        if let Some((pi, x, z, _)) = moving {
            app.last_move = Some((pi, x, z));
        }
        if app.anim.is_none() && app.focus < 0.03 {
            app.last_move = None;
        }

        // ---------------- input & logic ----------------
        let mut want_build = false;
        let human_turn = app.game.as_ref().map(|g| g.phase != Phase::GameOver && !g.cur().is_ai()).unwrap_or(false);
        // modal menus block game hotkeys so nothing fires behind them
        let modal = app.opt_open || app.mort_menu || app.build_menu || app.trade.open
            || app.net.popup.is_some() || app.net.screen == NetScreen::Panel;

        if app.game.is_some() {
            let cur_ai = {
                let g = app.game.as_ref().unwrap();
                g.phase != Phase::GameOver && g.cur().is_ai()
            };

            if cur_ai && !anim_active && !app.net.net_active {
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
                            if window.is_key_pressed(Key::J, KeyRepeat::No) && in_jail && jail_opts {
                                net_send(&mut app, NetCmd::Act { a: "jail".into(), space: None });
                            }
                            if window.is_key_pressed(Key::Space, KeyRepeat::No) && !awaiting_end {
                                net_send(&mut app, NetCmd::Act { a: "roll".into(), space: None });
                            }
                            if window.is_key_pressed(Key::E, KeyRepeat::No) && awaiting_end {
                                net_send(&mut app, NetCmd::Act { a: "end".into(), space: None });
                            }
                        }
                        Phase::Buy => {
                            if window.is_key_pressed(Key::B, KeyRepeat::No) {
                                net_send(&mut app, NetCmd::Act { a: "buy".into(), space: None });
                            }
                            if window.is_key_pressed(Key::P, KeyRepeat::No) {
                                net_send(&mut app, NetCmd::Act { a: "pass".into(), space: None });
                            }
                        }
                        Phase::Auction => {
                            // on the bidder's turn: B +10, N +50, P pass out
                            if window.is_key_pressed(Key::B, KeyRepeat::No) {
                                let amt = app.game.as_ref().map(|g| auc_bid_amount(g, 10));
                                if let Some(a) = amt { auc_act(&mut app, Some(a)); }
                            }
                            if window.is_key_pressed(Key::N, KeyRepeat::No) {
                                let amt = app.game.as_ref().map(|g| auc_bid_amount(g, 50));
                                if let Some(a) = amt { auc_act(&mut app, Some(a)); }
                            }
                            if window.is_key_pressed(Key::P, KeyRepeat::No) {
                                auc_act(&mut app, None);
                            }
                        }
                        _ => {}
                    }
                    if window.is_key_pressed(Key::H, KeyRepeat::No) {
                        let pick = { let g = app.game.as_ref().unwrap(); build_pick(g, &mut app.build_cycle) };
                        match pick {
                            Some(s) => net_send(&mut app, NetCmd::Act { a: "build".into(), space: Some(s) }),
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
                            if window.is_key_pressed(Key::J, KeyRepeat::No) && in_jail && jail_opts {
                                app.game.as_mut().unwrap().pay_jail_fee();
                            }
                            if window.is_key_pressed(Key::Space, KeyRepeat::No) {
                                let before = snap_positions(app.game.as_ref().unwrap());
                                app.game.as_mut().unwrap().roll();
                                if let Some(a) = make_anim(app.game.as_ref().unwrap(), &before) {
                                    app.anim = Some(a);
                                }
                            }
                            if window.is_key_pressed(Key::E, KeyRepeat::No) && awaiting_end {
                                app.game.as_mut().unwrap().end_turn();
                            }
                        }
                        Phase::Buy => {
                            if window.is_key_pressed(Key::B, KeyRepeat::No) {
                                let cur = app.game.as_ref().unwrap().current;
                                app.game.as_mut().unwrap().do_buy(cur);
                            }
                            if window.is_key_pressed(Key::P, KeyRepeat::No) {
                                app.game.as_mut().unwrap().pass_buy();
                            }
                        }
                        Phase::Auction => {
                            if window.is_key_pressed(Key::B, KeyRepeat::No) {
                                let amt = app.game.as_ref().map(|g| auc_bid_amount(g, 10));
                                if let Some(a) = amt { auc_act(&mut app, Some(a)); }
                            }
                            if window.is_key_pressed(Key::N, KeyRepeat::No) {
                                let amt = app.game.as_ref().map(|g| auc_bid_amount(g, 50));
                                if let Some(a) = amt { auc_act(&mut app, Some(a)); }
                            }
                            if window.is_key_pressed(Key::P, KeyRepeat::No) {
                                auc_act(&mut app, None);
                            }
                        }
                        _ => {}
                    }
                    if window.is_key_pressed(Key::H, KeyRepeat::No) {
                        want_build = true;
                    }
                }
            }

            if app.game.as_ref().unwrap().phase == Phase::GameOver
                && !app.net.net_active
                && window.is_key_pressed(Key::N, KeyRepeat::No)
            {
                app.game = None;
            }
        }
        if want_build {
            human_build(&mut app);
        }

        // ---- mouse state ----
        // Position: Pass mode + manual bounds check so hover doesn't stick to
        // the window edge when the cursor is outside (Clamp clamped out-of-bounds
        // coordinates and caused phantom hovers/clicks near the border).
        let mpos = window
            .get_mouse_pos(MouseMode::Pass)
            .map(|(x, y)| (x as i64, y as i64))
            .filter(|(x, y)| *x >= 0 && *y >= 0 && (*x as usize) < W && (*y as usize) < H);
        // Click: event-latched in the vendored minifb, so even a fast
        // press+release that happens between two frames still registers.
        let mouse_clicked = window.was_left_clicked();

        // ---- shoutbox ----
        // C toggles the box (anywhere while connected); clicking it focuses
        // the input; while focused it swallows ALL game/menu input.
        let shout_vis = shoutbox_visible(&app);
        if window.is_key_pressed(Key::C, KeyRepeat::No) && !app.net.chat_focus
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
            app.keyq.0.lock().unwrap().clear();
        }
        if app.net.chat_focus && shout_vis {
            if mouse_clicked && !shout_in {
                app.net.chat_focus = false;
            } else {
                chat_type(&mut app, &window);
            }
        } else if app.game.is_none() {
            let nsc = app.net.screen;
            let popup_on = app.net.popup.is_some();
            if nsc != NetScreen::Menu {
                // never keep characters typed outside the menu's text fields
                app.keyq.0.lock().unwrap().clear();
            }
            if popup_on {
                // ---- popup: modal over the menu, kind-aware ----
                let kind_join = matches!(app.net.popup, Some(NetPopup::Joined(_)));
                let kind_resume = matches!(app.net.popup, Some(NetPopup::ResumeSaved));
                let passive = matches!(app.net.popup,
                    Some(NetPopup::Waiting) | Some(NetPopup::Started)
                        | Some(NetPopup::Ended(_)) | Some(NetPopup::Left(_)));
                let hov = mpos.and_then(|(mx, my)| ui::net_popup_hit(mx, my, W, H));
                if mouse_clicked || (passive && !window.get_keys_pressed(KeyRepeat::No).is_empty()) {
                    if kind_join && hov == Some(ui::NetPopupAction::Join) { net_enter_game(&mut app); }
                    else if kind_resume && hov == Some(ui::NetPopupAction::Join) { net_resume_saved(&mut app); }
                    else if kind_resume && hov == Some(ui::NetPopupAction::Later) { net_keep_saved(&mut app); }
                    else { app.net.popup = None; }
                }
                if !passive {
                    if window.is_key_pressed(Key::Y, KeyRepeat::No) {
                        if kind_resume { net_resume_saved(&mut app); } else { net_enter_game(&mut app); }
                    }
                    if window.is_key_pressed(Key::N, KeyRepeat::No) && kind_resume {
                        net_keep_saved(&mut app);
                    }
                }
            } else if nsc == NetScreen::Menu {
                // ---- network menu: text fields + buttons ----
                let nh = mpos.map(|(mx, my)| ui::net_menu_hit(mx, my, W, H)).unwrap_or(ui::NetHit::None);
                if mouse_clicked {
                    match nh {
                        ui::NetHit::Field(i) => app.net.focus = Some(i),
                        ui::NetHit::Connect => net_connect(&mut app),
                        ui::NetHit::Host => net_host_game(&mut app),
                        ui::NetHit::Join => net_join_game(&mut app),
                        ui::NetHit::Game(i) => {
                            let req = app.net.games.get(i)
                                .filter(|g| !g.started && app.net.connected)
                                .map(|g| (g.name.clone(), net_player_name(&app)));
                            if let Some((game, name)) = req {
                                app.net.status = format!("JOINING '{}' ...", game);
                                app.net.status_err = false;
                                net_send(&mut app, NetCmd::JoinGame { game, name });
                            }
                        }
                        ui::NetHit::Back => { app.net.screen = NetScreen::Off; app.net.focus = None; }
                        ui::NetHit::None => app.net.focus = None,
                    }
                }
                if let Some(f) = app.net.focus {
                    // Ctrl+V: paste from the system clipboard (IP / URL / names)
                    let ctrl = window.is_key_down(Key::LeftCtrl) || window.is_key_down(Key::RightCtrl);
                    if ctrl && window.is_key_pressed(Key::V, KeyRepeat::No) {
                        let lim = net_field_limit(f);
                        let ok = net_field_ok(f);
                        match clipboard_read() {
                            Some(txt) => {
                                let field = net_field_mut(&mut app, f);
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
                    let chars: Vec<char> = std::mem::take(&mut *app.keyq.0.lock().unwrap());
                    let lim = net_field_limit(f);
                    let ok = net_field_ok(f);
                    let field = net_field_mut(&mut app, f);
                    for c in chars {
                        if ok(c) && field.chars().count() < lim { field.push(c); }
                    }
                    if window.get_keys_pressed(KeyRepeat::No).contains(&Key::Backspace) {
                        field.pop();
                    }
                } else {
                    // no field focused: drop stale characters so they never
                    // land in a field later
                    app.keyq.0.lock().unwrap().clear();
                }
            } else if nsc == NetScreen::Panel {
                // ---- lobby panel over the menu ----
                if app.rules_menu {
                    // the rules menu is modal on top of the lobby: only its
                    // rows / DONE answer, clicks must never reach the lobby
                    // buttons underneath
                    if window.is_key_pressed(Key::Enter, KeyRepeat::No) {
                        app.rules_menu = false;
                    }
                    if mouse_clicked {
                        let ih = mpos.map(|(mx, my)| ui::ig::hit(mx, my, &rules_menu_hitctx(&app, true))).unwrap_or(IHit::None);
                        match ih {
                            IHit::RulesRow(i) => toggle_rules(&mut app, i),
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
                        if let Some(a) = act { net_panel_action(&mut app, a); }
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
                            IHit::RulesRow(i) => toggle_rules(&mut app, i),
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
                        ui::Hit::Lang(li) => { app.lang = lang_order[li]; }
                        ui::Hit::Net => {
                            if app.net.client.is_some() { app.net.screen = NetScreen::Panel; }
                            else { app.net.screen = NetScreen::Menu; }
                            app.net.focus = None;
                        }
                        ui::Hit::Rules => { app.rules_menu = true; }
                        ui::Hit::Start => {
                            let seed = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH).unwrap()
                                .as_nanos() as u64;
                            app.game = Some(Game::new_lang(app.kinds, app.count, seed, app.lang));
                            app.game.as_mut().unwrap().rules = app.rules;
                            note_toss(&mut app);
                            app.ai_timer = 1.0;
                            app.mort_menu = false; app.build_menu = false;
                            app.opt_open = false;
                            trade_clear(&mut app);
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
            if window.is_key_pressed(Key::Up, KeyRepeat::No) && app.sel > 0 { app.sel -= 1; }
            // sel == count selects the language row
            if window.is_key_pressed(Key::Down, KeyRepeat::No) && app.sel + 1 <= app.count { app.sel += 1; }
            if app.sel < app.count {
                if window.is_key_pressed(Key::Left, KeyRepeat::No) || window.is_key_pressed(Key::Right, KeyRepeat::No) {
                    app.kinds[app.sel] = match app.kinds[app.sel] {
                        Kind::Human => Kind::Ai,
                        Kind::Ai => Kind::Human,
                    };
                }
            } else {
                // language row: cycle US -> NL -> UK -> DE -> US
                if window.is_key_pressed(Key::Right, KeyRepeat::No) || window.is_key_pressed(Key::Left, KeyRepeat::No) {
                    let cur = lang_order.iter().position(|&l| l == app.lang).unwrap_or(0);
                    let dir = if window.is_key_pressed(Key::Right, KeyRepeat::No) { 1 } else { 3 };
                    app.lang = lang_order[(cur + dir) % 4];
                }
            }
            if window.is_key_pressed(Key::Key2, KeyRepeat::No) { app.count = 2; app.sel = app.sel.min(1); }
            if window.is_key_pressed(Key::Key3, KeyRepeat::No) { app.count = 3; app.sel = app.sel.min(2); }
            if window.is_key_pressed(Key::Key4, KeyRepeat::No) { app.count = 4; app.sel = app.sel.min(3); }
            if app.rules_menu && window.is_key_pressed(Key::Enter, KeyRepeat::No) {
                app.rules_menu = false;
            } else if window.is_key_pressed(Key::Enter, KeyRepeat::No) {
                let seed = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH).unwrap()
                    .as_nanos() as u64;
                app.game = Some(Game::new_lang(app.kinds, app.count, seed, app.lang));
                app.game.as_mut().unwrap().rules = app.rules;
                note_toss(&mut app);
                app.ai_timer = 1.0;
                app.mort_menu = false; app.build_menu = false;
                app.opt_open = false;
                trade_clear(&mut app);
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
                trade_clear(&mut app);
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
                let tr = if app.trade.open {
                    g.player_props(g.current).len().max(g.player_props(tgt).len())
                } else { 0 };
                let auc_showing = g.phase == Phase::Auction;
                (human_buy && g.buy_space.is_some(), end_show, g.player_props(g.current).len(),
                 g.phase == Phase::GameOver, tr, auc_showing)
            };
            // popup over the game: kind-aware; passive notices dismiss on
            // any key, Y/N answer the interactive ones
            if app.net.popup.is_some() {
                let kind_resume = matches!(app.net.popup, Some(NetPopup::ResumeSaved));
                let kind_trade = matches!(app.net.popup, Some(NetPopup::TradeOffer { .. }));
                let passive = matches!(app.net.popup,
                    Some(NetPopup::Waiting) | Some(NetPopup::Started)
                        | Some(NetPopup::Ended(_)) | Some(NetPopup::Left(_)));
                if passive && !window.get_keys_pressed(KeyRepeat::No).is_empty() {
                    app.net.popup = None;
                } else if !passive {
                    if window.is_key_pressed(Key::Y, KeyRepeat::No) {
                        if kind_trade {
                            net_send(&mut app, NetCmd::TradeResp { ok: true });
                            app.net.popup = None;
                        } else if kind_resume { net_resume_saved(&mut app); } else { net_enter_game(&mut app); }
                    }
                    if window.is_key_pressed(Key::N, KeyRepeat::No) && (kind_resume || kind_trade) {
                        if kind_trade {
                            net_send(&mut app, NetCmd::TradeResp { ok: false });
                            app.net.popup = None;
                        } else {
                            net_keep_saved(&mut app);
                        }
                    }
                }
            }
            // the house-rules menu closes with Escape / Enter like other menus
            let rules_was_open = app.rules_menu;
            if rules_was_open
                && (window.is_key_pressed(Key::Escape, KeyRepeat::No)
                    || window.is_key_pressed(Key::Enter, KeyRepeat::No))
            {
                app.rules_menu = false;
            }
            // Escape peels back one layer: an open sub-menu closes first, then
            // an in-play game (or a joined net room) is abandoned back to the
            // start menu. Only the start menu itself exits the program.
            if !rules_was_open && window.is_key_pressed(Key::Escape, KeyRepeat::No) {
                if escape_press(&mut app) {
                    app.quit = true;
                }
            }
            if app.net.popup.is_none() && window.is_key_pressed(Key::Tab, KeyRepeat::No) {
                app.opt_open = !app.opt_open;
                if app.opt_open { app.mort_menu = false; app.build_menu = false; trade_clear(&mut app); }
            }
            // T opens/closes the trade menu: your turn only, no buy popup up
            if window.is_key_pressed(Key::T, KeyRepeat::No)
                && human_turn && !anim_active && !buy_showing && app.net.popup.is_none()
            {
                if app.net.net_active && app.trade.await_resp {
                    // T while waiting: withdraw the pending network offer
                    net_send(&mut app, NetCmd::TradeCancel);
                    app.trade.await_resp = false;
                } else if app.trade.open {
                    trade_clear(&mut app);
                } else {
                    open_trade_menu(&mut app);
                }
            }
            let hctx = ui::HitCtx {
                bld: app.build_menu,
                bld_rows: app.game.as_ref().map(|g| g.build_menu_spaces(g.current).len()).unwrap_or(0),
                w: W, h: H,
                buy: buy_showing,
                buy_rect: ui::ig::buy_slot(W, H),
                end: end_show,
                mort: app.mort_menu,
                mort_rows,
                opt_open: app.opt_open,
                game_over,
                trade: app.trade.open,
                trade_await: app.trade.await_resp,
                trade_rows,
                net_popup: app.net.popup.is_some(),
                net_panel: app.net.screen == NetScreen::Panel,
                rules_menu: app.rules_menu,
                auc: auc_showing,
                np_host: app.net.host,
                np_started: app.net.started,
                np_active: app.net.net_active,
                np_humans: ui::lobby_humans(&app.net.lobby),
            };
            let ihit = match mpos {
                Some((mx, my)) => ui::ig::hit(mx, my, &hctx),
                None => IHit::None,
            };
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
                            park_local_for_net(&mut app);
                        }
                    }
                }
                match ihit {
                    IHit::Buy => {
                        // in a network game the click is an INTENTION: the
                        // server decides, the client never mutates game state
                        if app.net.net_active {
                            net_send(&mut app, NetCmd::Act { a: "buy".into(), space: None });
                        } else if let Some(g) = app.game.as_mut() {
                            g.do_buy(g.current);
                        }
                    }
                    IHit::Pass => {
                        if app.net.net_active {
                            net_send(&mut app, NetCmd::Act { a: "pass".into(), space: None });
                        } else if let Some(g) = app.game.as_mut() {
                            g.pass_buy();
                        }
                    }
                    IHit::EndTurn => {
                        let my = {
                            let g = app.game.as_ref().unwrap();
                            !app.net.net_active || g.current == app.net.seat
                        };
                        if my && !anim_active {
                            if app.net.net_active {
                                net_send(&mut app, NetCmd::Act { a: "end".into(), space: None });
                            } else {
                                app.game.as_mut().unwrap().end_turn();
                            }
                        }
                    }
                    IHit::MortRow(k) => { app.mort_sel = k; }
                    IHit::BldClose => app.build_menu = false,
                    IHit::BldPlus(k) | IHit::BldSell(k) => {
                        let plus = ihit == IHit::BldPlus(k);
                        let s = match app.game.as_ref() {
                            Some(g) => g.build_menu_spaces(g.current).get(k).copied(),
                            None => None,
                        };
                        if let Some(s) = s {
                            if app.net.net_active {
                                // the server validates and applies the transaction
                                net_send(&mut app, NetCmd::Act {
                                    a: if plus { "build" } else { "sell" }.into(),
                                    space: Some(s),
                                });
                            } else if let Some(g) = app.game.as_mut() {
                                let p = g.current;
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
                        let target = {
                            let g = app.game.as_ref().unwrap();
                            let props = g.player_props(g.current);
                            if app.mort_sel < props.len() { Some(props[app.mort_sel]) } else { None }
                        };
                        if let Some(s) = target {
                            if app.net.net_active {
                                // the server validates and applies the action
                                net_send(&mut app, NetCmd::Act {
                                    a: if unm { "unmortgage" } else { "mortgage" }.into(),
                                    space: Some(s),
                                });
                            } else if let Some(g) = app.game.as_mut() {
                                let p = g.current;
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
                            let cur = lang_order.iter().position(|&l| l == app.lang).unwrap_or(0);
                            app.lang = lang_order[(cur + 1) % 4];
                            if let Some(g) = app.game.as_mut() { g.language = app.lang; }
                        }
                        1 => app.cam_auto = !app.cam_auto,
                        2 => {
                            // NETWORK: open the lobby panel when connected
                            app.opt_open = false;
                            if app.net.client.is_some() {
                                app.net.screen = NetScreen::Panel;
                            } else if let Some(g) = app.game.as_mut() {
                                g.log("NOT CONNECTED TO A SERVER".to_string());
                            }
                        }
                        3 => {
                            // TRADE MENU - in network games the offer goes
                            // through the server (same menu as local)
                            app.opt_open = false;
                            if human_turn && !anim_active && !buy_showing && !app.trade.await_resp {
                                open_trade_menu(&mut app);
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
                            trade_clear(&mut app);
                        }
                        _ => app.quit = true,
                    },
                    // ---- trade menu clicks ----
                    IHit::TradeChip(false, i) => {
                        let s = {
                            let g = app.game.as_ref().unwrap();
                            let p = g.player_props(g.current);
                            p.get(i).copied()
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
                            p.get(i).copied()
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
                            let t = if side == 0 { g.current } else { app.trade.target.min(g.players.len() - 1) };
                            g.players[t].cash as i64
                        };
                        let cur = if side == 0 { app.trade.cash_out as i64 } else { app.trade.cash_in as i64 };
                        let nv = (cur + delta as i64 * 50).clamp(0, max) as u32;
                        if side == 0 { app.trade.cash_out = nv; } else { app.trade.cash_in = nv; }
                    }
                    IHit::TradeTgt(dir) => trade_cycle_target(&mut app, dir),
                    IHit::TradePropose => trade_propose(&mut app),
                    IHit::TradeCancel => trade_clear(&mut app),
                    IHit::TradeAccept => trade_finish(&mut app, true),
                    IHit::TradeReject => trade_finish(&mut app, false),
                    IHit::NetPopup(a) => {
                        let kind_join = matches!(app.net.popup, Some(NetPopup::Joined(_)));
                        let kind_resume = matches!(app.net.popup, Some(NetPopup::ResumeSaved));
                        let kind_trade = matches!(app.net.popup, Some(NetPopup::TradeOffer { .. }));
                        match (kind_join, kind_resume, kind_trade, a) {
                            (true, _, _, ui::NetPopupAction::Join) => net_enter_game(&mut app),
                            (_, true, _, ui::NetPopupAction::Join) => net_resume_saved(&mut app),
                            (_, _, true, ui::NetPopupAction::Join) => {
                                net_send(&mut app, NetCmd::TradeResp { ok: true });
                                app.net.popup = None;
                            }
                            (_, true, _, ui::NetPopupAction::Later) => net_keep_saved(&mut app),
                            (_, _, true, ui::NetPopupAction::Later) => {
                                net_send(&mut app, NetCmd::TradeResp { ok: false });
                                app.net.popup = None;
                            }
                            _ => app.net.popup = None,
                        }
                    }
                    IHit::NetPanel(a) => net_panel_action(&mut app, a),
                    IHit::RulesRow(i) => toggle_rules(&mut app, i),
                    IHit::RulesDone => { app.rules_menu = false; }
                    IHit::AucBid(step) => {
                        let amt = app.game.as_ref().map(|g| auc_bid_amount(g, step));
                        if let Some(a) = amt { auc_act(&mut app, Some(a)); }
                    }
                    IHit::AucPass => auc_act(&mut app, None),
                    IHit::GoNew => {
                        if app.net.net_active {
                            if let Some(g) = app.game.as_mut() { g.log("NETWORK GAME: THE HOST CAN RESTART VIA OPTIONS > NETWORK".to_string()); }
                        } else {
                            let seed = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH).unwrap()
                                .as_nanos() as u64;
                            if let Some(g) = app.game.as_ref() {
                                app.game = Some(Game::new_lang(app.kinds, app.count, seed, g.language));
                                app.game.as_mut().unwrap().rules = app.rules;
                            }
                            note_toss(&mut app);
                            app.ai_timer = 1.0;
                            app.mort_menu = false; app.build_menu = false;
                            app.opt_open = false;
                            app.anim = None;
                            app.focus = 0.0;
                            app.last_move = None;
                            trade_clear(&mut app);
                        }
                    }
                    IHit::GoMenu => {
                        if app.net.net_active {
                            net_disconnect(&mut app);
                        } else {
                            app.game = None;
                            app.anim = None;
                            app.focus = 0.0;
                            app.last_move = None;
                            trade_clear(&mut app);
                        }
                    }
                    _ => {}
                }
            }

            // ---- trade menu keyboard ----
            if app.net.popup.is_none() && app.trade.open && !app.trade.await_resp {
                if window.is_key_pressed(Key::Enter, KeyRepeat::No) {
                    trade_propose(&mut app);
                }
            } else if app.net.popup.is_none() && app.trade.open {
                if window.is_key_pressed(Key::Y, KeyRepeat::No) {
                    trade_finish(&mut app, true);
                } else if window.is_key_pressed(Key::N, KeyRepeat::No) {
                    trade_finish(&mut app, false);
                }
            }

            // ---- build / sell menu keyboard ----
            if window.is_key_pressed(Key::B, KeyRepeat::No) && human_turn && !anim_active
                && !app.trade.open && app.net.popup.is_none()
                && (!app.net.net_active
                    || app.game.as_ref().map(|g| g.current == app.net.seat).unwrap_or(false))
                && app.game.as_ref().map(|g| g.phase != Phase::Auction).unwrap_or(false) {
                let openable = app.game.as_ref()
                    .map(|g| !g.build_menu_spaces(g.current).is_empty())
                    .unwrap_or(false);
                if app.build_menu {
                    app.build_menu = false;
                } else if openable {
                    app.build_menu = true;
                    app.mort_menu = false;
                    app.opt_open = false;
                }
            }

            // ---- mortgage menu keyboard ----
            let mut m_toggled = false;
            if window.is_key_pressed(Key::M, KeyRepeat::No) && human_turn && !anim_active && !app.trade.open && app.net.popup.is_none() {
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
                    g.player_props(g.current)
                };
                if props.is_empty() { app.mort_menu = false; app.build_menu = false; }
                if window.is_key_pressed(Key::Up, KeyRepeat::No) && app.mort_sel > 0 { app.mort_sel -= 1; }
                if window.is_key_pressed(Key::Down, KeyRepeat::No) && app.mort_sel + 1 < props.len() { app.mort_sel += 1; }
                if !props.is_empty() && app.mort_sel < props.len() {
                    let s = props[app.mort_sel];
                    let p = app.game.as_ref().unwrap().current;
                    if window.is_key_pressed(Key::U, KeyRepeat::No) {
                        if app.net.net_active {
                            net_send(&mut app, NetCmd::Act { a: "unmortgage".into(), space: Some(s) });
                        } else {
                            let g = app.game.as_mut().unwrap();
                            if !g.unmortgage_property(p, s) {
                                g.log("CANNOT UNMORTGAGE (NOT ENOUGH CASH)".to_string());
                            }
                        }
                    } else if window.is_key_pressed(Key::X, KeyRepeat::No) {
                        if app.net.net_active {
                            net_send(&mut app, NetCmd::Act { a: "mortgage".into(), space: Some(s) });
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
        if !in_game || (app.cam_auto && !anim_active) {
            app.cam_azim += dt * 1.5;
        }
        if in_game {
            if window.is_key_down(Key::Left) { app.cam_azim -= dt * 30.0; }
            if window.is_key_down(Key::Right) { app.cam_azim += dt * 30.0; }
            if window.is_key_down(Key::Up) { app.cam_elev = (app.cam_elev + dt * 25.0).min(70.0); }
            if window.is_key_down(Key::Down) { app.cam_elev = (app.cam_elev - dt * 25.0).max(18.0); }
            if window.is_key_down(Key::Equal) { app.cam_dist = (app.cam_dist - dt * 8.0).max(9.0); }
            if window.is_key_down(Key::Minus) { app.cam_dist = (app.cam_dist + dt * 8.0).min(24.0); }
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
                scene::build_scene(&mut scene, &app.preview);
                let cam = Camera::orbit([0.0, 0.0, 0.0], 21.5, 38.0, app.cam_azim * 0.5);
                render::render(&mut fb, &mut zbuf, &cam, &scene, scene::board_textures(), W, H);
                let hover = match mpos {
                    Some((mx, my)) => ui::layout::hit(mx, my, app.count),
                    None => ui::Hit::None,
                };
                ui::draw_setup(&mut fb, W, H, app.count, &app.kinds, app.sel, app.lang, hover, app.time, app.net.client.is_some());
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
                        hover: nh,
                    };
                    ui::draw_net_menu(&mut fb, W, H, &view, app.time);
                }
                if app.net.screen == NetScreen::Panel {
                    let pv = net_panel_view(&app);
                    let hov = mpos.and_then(|(mx, my)| ui::net_panel_hit(mx, my, &pv, W, H));
                    ui::draw_net_panel(&mut fb, W, H, &pv, hov, app.time);
                }
                if let Some(pt) = app.net.popup_text() {
                    let view = ui::NetPopupView { title: pt.title, line1: &pt.l1, line2: &pt.l2, line3: pt.l3.clone(), buttons: pt.buttons, btn0: pt.b0, btn1: pt.b1 };
                    let hov = mpos.and_then(|(mx, my)| ui::net_popup_hit(mx, my, W, H));
                    ui::draw_net_popup(&mut fb, W, H, &view, hov, app.time);
                }
                if shoutbox_visible(&app) {
                    ui::draw_shoutbox(&mut fb, W, H, &app.net.chat, &app.net.chat_input, app.net.chat_focus, app.time, 0);
                }
                if app.rules_menu {
                    // modal house-rules card on top of the start menu / lobby
                    // (drawn AFTER its hit test so hover lights up the row)
                    let rr = rules_menu_rules(&app);
                    let ih = mpos.map(|(mx, my)| ui::ig::hit(mx, my, &rules_menu_hitctx(&app, app.net.screen == NetScreen::Panel))).unwrap_or(IHit::None);
                    ui::draw_rules_menu(&mut fb, W, H, &rr, ih, app.time);
                }
            }
            Some(g) => {
                scene::set_lang(g.language);
                scene::build_scene_at(&mut scene, g, moving);
                let mut target = [0.0_f32, 0.1, 0.0];
                let mut dist = app.cam_dist;
                if let Some((_, x, z)) = app.last_move {
                    let f = app.focus * 0.85;
                    target = [x * f, 0.15, z * f];
                    dist = app.cam_dist + (9.5 - app.cam_dist) * app.focus;
                }
                let cam = Camera::orbit(target, dist, app.cam_elev, app.cam_azim);
                render::render(&mut fb, &mut zbuf, &cam, &scene, scene::board_textures(), W, H);
                ui::draw_board_labels(&mut fb, W, H, g, &cam, moving);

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
                let hctx = ui::HitCtx {
                bld: app.build_menu,
                bld_rows: app.game.as_ref().map(|g| g.build_menu_spaces(g.current).len()).unwrap_or(0),
                    w: W, h: H, buy: buy_showing, buy_rect: ui::ig::buy_slot(W, H), end: end_show, mort: app.mort_menu,
                    mort_rows, opt_open: app.opt_open, game_over,
                    trade: app.trade.open, trade_await: app.trade.await_resp, trade_rows,
                    net_popup: app.net.popup.is_some(),
                    net_panel: app.net.screen == NetScreen::Panel,
                    rules_menu: app.rules_menu,
                    auc: auc_showing,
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
                ui::draw_game_ui(&mut fb, W, H, g, &prompt, my_turn_net, ihit, app.time, shoutbox_visible(&app), buy_showing,
                    auc_showing && auc_my_turn(&app));
                ui::draw_options_pill(&mut fb, W, H, app.opt_open, ihit);
                if app.opt_open {
                    ui::draw_options_menu(&mut fb, W, H,
                        &ui::OptState {
                            lang: app.lang.name(),
                            spin: app.cam_auto,
                            net: if app.net.net_active { "IN GAME" } else if app.net.client.is_some() { "CONNECTED" } else { "OFF" },
                        }, ihit);
                }
                if app.mort_menu {
                    ui::draw_mortgage_panel(&mut fb, W, H, g, app.mort_sel, ihit);
                }
                // the build menu is its own modal - it must NOT hide inside
                // the mortgage menu, or it never shows on its own (network
                // games hit this because the mortgage menu never opens there)
                if app.build_menu {
                    if let Some(g) = app.game.as_ref() {
                        ui::draw_build_menu(&mut fb, W, H, g, ihit);
                    }
                }
                if app.trade.open {
                    let tgt = app.trade.target.min(g.players.len() - 1);
                    let your = g.player_props(g.current);
                    let theirs = g.player_props(tgt);
                    ui::draw_trade_menu(&mut fb, W, H, g, &ui::TradeView {
                        your_props: &your,
                        their_props: &theirs,
                        give: &app.trade.give,
                        get: &app.trade.get,
                        cash_out: app.trade.cash_out,
                        cash_in: app.trade.cash_in,
                        your_name: &g.players[g.current].name,
                        their_name: &g.players[tgt].name,
                        your_color: g.players[g.current].color,
                        their_color: g.players[tgt].color,
                        await_resp: app.trade.await_resp,
                        cur: g.language.cur(),
                    }, ihit, app.time);
                }
                if app.net.screen == NetScreen::Panel {
                    let pv = net_panel_view(&app);
                    let hov = match ihit { IHit::NetPanel(a) => Some(a), _ => None };
                    ui::draw_net_panel(&mut fb, W, H, &pv, hov, app.time);
                }
                // "network waiting" strip: a local game runs while the
                // lobby waits for the other players
                // (hidden while the buy card is up: both live in the top band)
                if !app.net.net_active && app.net.connected && !app.net.lobby.is_empty() && !app.net.started && !buy_showing {
                    let line = net_waiting_line(&app);
                    ui::draw_net_strip(&mut fb, W, H, &line, app.time);
                }
                if shoutbox_visible(&app) {
                    let shout_shift = if buy_card_up(&app) || auc_up(&app) { ui::ig::BUY_CARD_H + 8 } else { 0 };
                    ui::draw_shoutbox(&mut fb, W, H, &app.net.chat, &app.net.chat_input, app.net.chat_focus, app.time, shout_shift);
                }
                if let Some(pt) = app.net.popup_text() {
                    let view = ui::NetPopupView { title: pt.title, line1: &pt.l1, line2: &pt.l2, line3: pt.l3.clone(), buttons: pt.buttons, btn0: pt.b0, btn1: pt.b1 };
                    let hov = match ihit { IHit::NetPopup(a) => Some(a), _ => None };
                    ui::draw_net_popup(&mut fb, W, H, &view, hov, app.time);
                }
                if g.phase == Phase::GameOver {
                    ui::draw_game_over(&mut fb, W, H, g, ihit);
                }
            }
        }

        window.update_with_buffer(&fb, W, H).unwrap();
    }
}

#[cfg(test)]
mod rules_hit_tests {
    /// Regression: the house-rules menu draws `ig::RULES_ROWS` rows and the
    /// mouse hit test must answer a click for EVERY one of them. The
    /// free-parking row was once drawn but unclickable because the hit loop
    /// was still hardcoded to 4 rows.
    #[test]
    fn all_drawn_rules_rows_are_clickable() {
        use crate::ui::{ig, IHit};
        let (w, h) = (1024usize, 768usize);
        let c = crate::ui::HitCtx {
            w, h, buy: false, buy_rect: (0, 0, 0, 0), end: false,
            mort: false, mort_rows: 0, bld: false, bld_rows: 0,
            opt_open: false, game_over: false, trade: false,
            trade_await: false, trade_rows: 0, net_popup: false,
            net_panel: false, np_host: false, np_started: false,
            np_active: false, np_humans: 0, rules_menu: true, auc: false,
        };
        for i in 0..ig::RULES_ROWS {
            let (x, y, rw, rh) = ig::rules_row(i, w, h);
            assert_eq!(ig::hit(x + rw / 2, y + rh / 2, &c), IHit::RulesRow(i),
                "rules row {} is drawn but not clickable", i);
        }
        let (dx, dy, dw, dh) = ig::rules_done(w, h);
        assert_eq!(ig::hit(dx + dw / 2, dy + dh / 2, &c), IHit::RulesDone);
    }
}
