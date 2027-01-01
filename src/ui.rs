// ui.rs - 2D overlay: panels, text, HUD. All menus share the same glass
// toolkit (menu_card / gloss_rect / gold brackets) started with the setup menu.

use crate::font;
use crate::game::{FreeParkingRule, Game, Kind, Phase, Rules, PLAYER_COLORS};
use crate::protocol::{DirServer, GameInfo};

pub const fn rgb(r: u8, g: u8, b: u8) -> u32 { ((r as u32) << 16) | ((g as u32) << 8) | b as u32 }

pub const GOLD: u32 = rgb(250, 205, 80);
const CARD_TOP: u32 = rgb(30, 42, 74);
const CARD_BOT: u32 = rgb(10, 14, 28);
const CARD_EDGE: u32 = rgb(90, 120, 180);

pub fn fill_rect(fb: &mut [u32], w: usize, h: usize, x: i64, y: i64, rw: i64, rh: i64, color: u32) {
    for py in y.max(0)..(y + rh).min(h as i64) {
        for px in x.max(0)..(x + rw).min(w as i64) {
            fb[py as usize * w + px as usize] = color;
        }
    }
}

#[allow(dead_code)]
pub fn panel(fb: &mut [u32], w: usize, h: usize, x: i64, y: i64, rw: i64, rh: i64) {
    fill_rect(fb, w, h, x - 2, y - 2, rw + 4, rh + 4, rgb(70, 90, 130));
    fill_rect(fb, w, h, x, y, rw, rh, rgb(13, 18, 32));
}

// ================= gloss toolkit (modern shiny UI) =================

fn lerp(a: u8, b: u8, t: f32) -> u8 {
    (a as f32 + (b as f32 - a as f32) * t).round() as u8
}

pub fn mix(c1: u32, c2: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    rgb(
        lerp((c1 >> 16) as u8, (c2 >> 16) as u8, t),
        lerp((c1 >> 8) as u8, (c2 >> 8) as u8, t),
        lerp(c1 as u8, c2 as u8, t),
    )
}

/// Rounded rect with vertical gradient, glossy top sheen, rim light and border.
pub fn gloss_rect(fb: &mut [u32], w: usize, h: usize, x: i64, y: i64, rw: i64, rh: i64, r: i64, top: u32, bot: u32, border: u32) {
    for py in y.max(0)..(y + rh).min(h as i64) {
        let vy = ((py - y) as f32 / (rh as f32).max(1.0)).min(1.0);
        let base = mix(top, bot, vy);
        // glossy sheen: top 45% brightened
        let sheen = if vy < 0.45 { 0.30 * (1.0 - vy / 0.45) } else { 0.0 };
        let col = mix(base, rgb(255, 255, 255), sheen);
        // corner rounding: distance into the rect from the nearest edge
        let v = (py - y).min(rh - 1 - (py - y));
        let (lx, rx) = match corner_inset(v, r) {
            Some(inset) => (x + inset, x + rw - 1 - inset),
            None => (x, x + rw - 1),
        };
        if lx > rx { continue; }
        let row = (py as usize) * w;
        for px in lx.max(0) ..= rx.min(w as i64 - 1) {
            fb[row + px as usize] = col;
        }
    }
    // border (approximate: top/bottom lines + side lines inset by r)
    if r > 0 {
        fill_rect(fb, w, h, x + r, y, rw - 2 * r, 1, border);
        fill_rect(fb, w, h, x + r, y + rh - 1, rw - 2 * r, 1, border);
        fill_rect(fb, w, h, x, y + r, 1, rh - 2 * r, border);
        fill_rect(fb, w, h, x + rw - 1, y + r, 1, rh - 2 * r, border);
    } else {
        fill_rect(fb, w, h, x, y, rw, 1, border);
        fill_rect(fb, w, h, x, y + rh - 1, rw, 1, border);
        fill_rect(fb, w, h, x, y, 1, rh, border);
        fill_rect(fb, w, h, x + rw - 1, y, 1, rh, border);
    }
}

/// horizontal inset for a rounded corner at distance v from the nearest
/// horizontal edge (used for both top and bottom corners)
fn corner_inset(v: i64, r: i64) -> Option<i64> {
    if r <= 0 || v >= r { return None; }
    let dx = r - v;
    Some(r - (((r * r - dx * dx) as f32).sqrt().round() as i64))
}

/// Gold corner brackets - the classic tray look used on every menu card.
fn brackets(fb: &mut [u32], w: usize, h: usize, x: i64, y: i64, rw: i64, rh: i64) {
    let bl = 20i64;
    let th = 3i64;
    fill_rect(fb, w, h, x + 6, y + 6, bl, th, GOLD);
    fill_rect(fb, w, h, x + 6, y + 6, th, bl, GOLD);
    fill_rect(fb, w, h, x + rw - 6 - bl, y + 6, bl, th, GOLD);
    fill_rect(fb, w, h, x + rw - 6 - th, y + 6, th, bl, GOLD);
    fill_rect(fb, w, h, x + 6, y + rh - 6 - th, bl, th, GOLD);
    fill_rect(fb, w, h, x + 6, y + rh - 6 - bl, th, bl, GOLD);
    fill_rect(fb, w, h, x + rw - 6 - bl, y + rh - 6 - th, bl, th, GOLD);
    fill_rect(fb, w, h, x + rw - 6 - th, y + rh - 6 - bl, th, bl, GOLD);
}

/// Per-glyph gold gradient title (bright gold top -> deep amber bottom).
fn title_gradient(fb: &mut [u32], w: usize, h: usize, cx: i64, y: i64, s: &str, sc: u32) {
    let tw = s.len() as i64 * 6 * sc as i64 - sc as i64;
    let x0 = cx - tw / 2;
    let gh = 7 * sc as i64;
    for (ci, ch_i) in s.chars().enumerate() {
        let gx = x0 + ci as i64 * 6 * sc as i64;
        for row in 0..7 {
            let vy = row as f32 / 6.0;
            let col = mix(rgb(255, 235, 150), rgb(255, 150, 40), vy);
            if let Some(bits) = font::glyph(ch_i as u8) {
                for colb in 0..5 {
                    if bits[row] & (1 << (4 - colb)) != 0 {
                        fill_rect(fb, w, h, gx + colb as i64 * sc as i64, y + row as i64 * sc as i64, sc as i64, sc as i64, col);
                    }
                }
            }
        }
    }
    let _ = gh;
}

/// The shared menu card: drop shadow, navy glass body, glass edge highlight,
/// red MONOPOLY accent bar and gold corner brackets. Title drawn centered
/// under the accent bar with the gold gradient.
fn menu_card(fb: &mut [u32], w: usize, h: usize, x: i64, y: i64, rw: i64, rh: i64, title: &str, sc: u32) {
    // drop shadow
    for s in (0..8).rev() {
        gloss_rect(fb, w, h, x - s, y - s + 4, rw + 2 * s, rh + 2 * s, 20 + s,
            rgb(0, 0, 0), rgb(0, 0, 0), rgb(0, 0, 0));
    }
    gloss_rect(fb, w, h, x, y, rw, rh, 18, CARD_TOP, CARD_BOT, CARD_EDGE);
    fill_rect(fb, w, h, x + 18, y + 1, rw - 36, 1, rgb(150, 180, 230));
    // red accent bar
    gloss_rect(fb, w, h, x + 16, y + 9, rw - 32, 4, 2, rgb(230, 60, 55), rgb(150, 20, 25), rgb(0, 0, 0));
    brackets(fb, w, h, x, y, rw, rh);
    title_gradient(fb, w, h, x + rw / 2, y + 20, title, sc);
}

/// Dim the whole screen smoothly so the 3D scene stays visible underneath.
fn dim_screen(fb: &mut [u32], w: usize, h: usize, modu: i64, color: u32) {
    let a = if modu <= 1 { 0.85 } else if modu == 2 { 0.75 } else { 0.35 };
    for i in 0..w * h {
        let p = fb[i];
        let r = lerp((p >> 16) as u8, (color >> 16) as u8, a);
        let g = lerp((p >> 8) as u8, (color >> 8) as u8, a);
        let b = lerp(p as u8, color as u8, a);
        fb[i] = rgb(r, g, b);
    }
}

/// Which menu element is under the mouse (or None).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    None,
    Count(usize), // 2, 3 or 4
    Row(usize),   // player row index
    Pill(usize),  // human/AI pill on row index
    Lang(usize),  // 0..3
    Start,
    Net,          // NETWORK button (main menu)
    Rules,        // HOUSE RULES button (main menu)
}

/// Lobby panel button ids (shared by draw + hit test).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum NetPanelAction { Start, StartNow, Ready(bool), Enter, Restart, Close, Disc, Players(usize), Rules }

/// Join-popup button ids.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum NetPopupAction { Join, Later }

/// Which element of the network menu the mouse is over / clicked.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum NetHit { None, Field(usize), Connect, Host, Join, Back, Game(usize), Rules, Public, Server }

/// Shared layout so drawing and mouse picking never disagree.
pub mod layout {
    pub const MX0: i64 = 340;
    pub const MX1: i64 = 940;
    pub fn chip(i: usize) -> (i64, i64, i64, i64) { (600 + (i - 2) as i64 * 76, 208, 64, 56) }
    pub fn row(i: usize) -> (i64, i64, i64, i64) { (MX0 + 24, 296 + i as i64 * 78, 552, 68) }
    pub fn pill(i: usize) -> (i64, i64, i64, i64) { let (x, y, w, _h) = row(i); (x + w - 190, y + 10, 176, 48) }
    // bottom edge of the last player row (rows start at 296, 78px each)
    pub fn rows_end(count: usize) -> i64 { 296 + count as i64 * 78 }
    pub fn lang(i: usize, count: usize) -> (i64, i64, i64, i64) { (444 + i as i64 * 100, rows_end(count) + 32, 84, 48) }
    pub fn start(count: usize) -> (i64, i64, i64, i64) { (470, rows_end(count) + 96, 340, 56) }
    // HOUSE RULES button: left of START GAME, same row
    pub fn rulesbtn(count: usize) -> (i64, i64, i64, i64) { (356, rows_end(count) + 96, 104, 56) }
    // NETWORK button: right of the language chips, same row
    pub fn netbtn(count: usize) -> (i64, i64, i64, i64) { (844, rows_end(count) + 32, 116, 48) }
    // card height so LANGUAGE/START/footer always sit inside the glass card
    pub fn card_h(count: usize) -> i64 { rows_end(count) + 172 }

    pub fn hit(mx: i64, my: i64, count: usize) -> super::Hit {
        for i in 2..=4 {
            let (x, y, w2, h) = chip(i);
            if mx >= x && mx < x + w2 && my >= y && my < y + h { return super::Hit::Count(i); }
        }
        for i in 0..count {
            let (x, y, w2, h) = row(i);
            let (px, py, pw, ph) = pill(i);
            // pill first (it sits on top of the row); test the MOUSE against the pill rect
            if mx >= px && mx < px + pw && my >= py && my < py + ph { return super::Hit::Pill(i); }
            if mx >= x && mx < x + w2 && my >= y && my < y + h { return super::Hit::Row(i); }
        }
        for i in 0..4 {
            let (x, y, w2, h) = lang(i, count);
            if mx >= x && mx < x + w2 && my >= y && my < y + h { return super::Hit::Lang(i); }
        }
        let (x, y, w2, h) = rulesbtn(count);
        if mx >= x && mx < x + w2 && my >= y && my < y + h { return super::Hit::Rules; }
        let (x, y, w2, h) = netbtn(count);
        if mx >= x && mx < x + w2 && my >= y && my < y + h { return super::Hit::Net; }
        let (x, y, w2, h) = start(count);
        if mx >= x && mx < x + w2 && my >= y && my < y + h { return super::Hit::Start; }
        super::Hit::None
    }
}

// ================= in-game hit testing (unified layout) =================

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum IHit {
    None,
    OptPill,
    Opt(usize),        // options menu item
    Buy,               // buy popup: BUY
    Pass,              // buy popup: PASS
    MortRow(usize),    // mortgage menu row
    MortMort,          // mortgage button
    MortUnmort,        // unmortgage button
    DebtBankrupt,      // debt banner: DECLARE BANKRUPTCY button
    GoNew,             // game over: new game
    GoMenu,            // game over: main menu
    TradeChip(bool, usize), // trade menu: toggle prop (col, row index)
    TradeCash(usize, i32), // trade menu: (0=out,1=in, -1/+/step)
    TradeJail(usize, i32), // trade menu: (0=give,1=get) jail-card stepper
    TradeScroll(usize, i32), // trade menu: scroll a property column (0=give,1=get; -1 up, +1 down)
    TradeTgt(i32),     // trade menu: cycle partner
    TradePropose,      // trade menu: PROPOSE
    EndTurn,           // END TURN button (after the move resolved)
    TradeCancel,       // trade menu: CANCEL / close
    TradeAccept,       // trade await: partner accepts
    TradeReject,       // trade await: partner rejects
    NetPopup(NetPopupAction), // join popup: join / not now
    NetPanel(NetPanelAction), // lobby panel buttons
    RulesRow(usize),    // house-rules menu: toggle row 0..2
    RulesDone,          // house-rules menu: DONE
    BldPlus(usize),     // build menu: build a house/hotel on row (visible index)
    BldSell(usize),     // build menu: sell a building from row (visible index)
    BldUp,              // build menu: scroll list up
    BldDown,            // build menu: scroll list down
    BldClose,           // build menu: CLOSE
    AucBid(u32),        // auction panel: bid +amount
    AucPass,            // auction panel: pass out
    Roll,               // the top prompt pill clicked while it says "roll the dice"
    DeedCard(usize),    // deeds panel: a deed card clicked -> inspect that space
    PlayerCard(usize),  // right panel: a player card clicked -> view their deeds
    DeedInspect,        // the left inspect popup card itself clicked -> dismiss it
    InspectMortgage,    // inspect popup: the toggle button under the card
                        // (mortgages an unmortgaged deed, unmortgages a
                        // mortgaged one - the app picks by game state)
    InspectClose,       // inspect popup: CLOSE button under the card
}

/// Everything the in-game hit test needs to know about visible UI.
#[derive(Clone)]
pub struct HitCtx {
    pub w: usize,
    pub h: usize,
    pub buy: bool,       // buy popup showing (modal)
    pub buy_rect: (i64, i64, i64, i64), // FOR SALE card rect (docked in panel)
    pub end: bool,       // END TURN button showing (clickable)
    pub mort: bool,      // mortgage menu open (modal)
    pub mort_rows: usize,
    pub bld: bool,       // build / sell menu open (modal)
    pub bld_rows: usize, // visible rows in the build menu
    pub opt_open: bool,
    pub game_over: bool, // game-over card (modal)
    pub trade: bool,     // trade menu open (modal)
    pub trade_await: bool, // trade: waiting for the human partner's answer
    pub trade_rows: usize, // visible property rows per column
    pub net_popup: bool,   // join popup showing (modal, topmost)
    pub net_panel: bool,   // lobby panel open (modal)
    pub np_host: bool,     // panel: we are the host
    pub np_started: bool,  // panel: game started
    pub np_active: bool,   // panel: playing the network game
    pub np_humans: usize,  // panel: humans in lobby
    pub rules_menu: bool,  // house-rules menu open (modal, topmost)
    pub auc: bool,         // auction panel docked at the panel bottom
    /// A debt banner is showing and this client may declare bankruptcy
    /// (the debtor's own seat, local game or network).
    pub debt_banner: bool,
    /// The top prompt pill is showing and is clickable to roll (it says
    /// "PRESS SPACE TO ROLL THE DICE" / "...ROLL FOR DOUBLES" in jail).
    pub roll_pill: bool,
    /// The exact prompt text, so the click target matches the painted pill.
    pub roll_text: String,
    /// Clickable deed cards in the deeds panel: (x, y, w, h, space) -
    /// unrotated card boxes from DeedPanelLayout. Empty outside a game.
    pub deed_rects: Vec<(i64, i64, i64, i64, usize)>,
    /// Clickable player cards in the right panel (index = player number).
    /// Empty outside a game.
    pub player_cards: Vec<(i64, i64, i64, i64)>,
    /// Rect of the left-side deed inspect popup while it is showing.
    pub inspect_rect: Option<(i64, i64, i64, i64)>,
    /// True while the inspect popup may show its action buttons: it is
    /// showing, the viewer is on their own turn, and no modal menu is open
    /// on top of the popup.
    pub inspect_actions: bool,
}

pub mod ig {
    use super::*;

    pub const OPT_ITEMS: usize = 7;

    fn inr(mx: i64, my: i64, x: i64, y: i64, rw: i64, rh: i64) -> bool {
        mx >= x && mx < x + rw && my >= y && my < y + rh
    }

    pub fn opt_pill(h: usize) -> (i64, i64, i64, i64) { (14, h as i64 - 52, 190, 36) }
    pub fn opt_card(h: usize) -> (i64, i64, i64, i64) {
        let (x, y, _, _) = opt_pill(h);
        let ch = 60 + OPT_ITEMS as i64 * 40 + 12;
        (x, y - 10 - ch, 330, ch)
    }
    pub fn opt_item(i: usize, h: usize) -> (i64, i64, i64, i64) {
        let (x, y, w2, _) = opt_card(h);
        (x + 14, y + 52 + i as i64 * 40, w2 - 28, 34)
    }

    /// FOR SALE card height. The card docks INTO the right panel, in place
    /// of the CURRENT SPACE block while it is up: a top-band card sits over
    /// the board whenever the camera zooms on a landing or rotates away
    /// (exactly what players kept complaining about). The panel column is
    /// the only screen region the 3D board can never intrude into.
    pub const BUY_CARD_H: i64 = 186;

    /// Where the FOR SALE card docks: the BOTTOM of the right panel, same
    /// column/width as the shoutbox. While the card is up the shoutbox
    /// shifts up above it (shoutbox_rect takes the same shift).
    pub fn buy_slot(w: usize, h: usize) -> (i64, i64, i64, i64) {
        (w as i64 - 328, h as i64 - 12 - BUY_CARD_H, 306, BUY_CARD_H)
    }
    pub fn buy_btn(which: usize, card: (i64, i64, i64, i64)) -> (i64, i64, i64, i64) {
        let (x, y, rw, _) = card;
        let bw = (rw - 44) / 2;
        if which == 0 { (x + 16, y + BUY_CARD_H - 58, bw, 44) } else { (x + 28 + bw, y + BUY_CARD_H - 58, bw, 44) }
    }

    /// House-rules menu (modal card, centered).
    pub const RULES_ROWS: usize = 5;
    pub fn rules_card(w: usize, h: usize) -> (i64, i64, i64, i64) { (w as i64 / 2 - 260, h as i64 / 2 - 234, 520, 468) }
    pub fn rules_row(i: usize, w: usize, h: usize) -> (i64, i64, i64, i64) {
        let (x, y, _, _) = rules_card(w, h);
        (x + 24, y + 64 + i as i64 * 64, 472, 52)
    }
    pub fn rules_done(w: usize, h: usize) -> (i64, i64, i64, i64) {
        let (x, y, rw, rh) = rules_card(w, h);
        (x + rw / 2 - 100, y + rh - 56, 200, 42)
    }

    /// Auction panel buttons inside the docked card: +10 / +50 / PASS OUT.
    pub fn auc_btn(which: usize, card: (i64, i64, i64, i64)) -> (i64, i64, i64, i64) {
        let (x, y, rw, _) = card;
        let bw = (rw - 40) / 3;
        (x + 12 + which as i64 * (bw + 8), y + BUY_CARD_H - 58, bw, 44)
    }

    /// END TURN button: big, bottom centre, clear of every other element.
    pub fn end_btn(w: usize, h: usize) -> (i64, i64, i64, i64) {
        ((w as i64 / 2 - 115), (h as i64 - 84), 230, 52)
    }

    /// DECLARE BANKRUPTCY button on the debt banner: centred, just above
    /// the END TURN slot, clear of the prompt pill and the board.
    pub fn debt_bk_btn(w: usize, h: usize) -> (i64, i64, i64, i64) {
        ((w as i64 / 2 - 130), (h as i64 - 150), 260, 44)
    }

    /// The top prompt pill's rect. Mirrors the draw code in `draw_game_ui`
    /// (scale-2 font, 6px advance, +36px padding) so the click target lines up
    /// with what is painted. `text` is the prompt currently shown.
    pub fn prompt_pill(w: usize, h: usize, text: &str) -> (i64, i64, i64, i64) {
        let _ = h;
        let sc = 2i64;
        let tw = text.len() as i64 * 6 * sc - sc;
        let pw = tw + 36;
        let cx = (w as i64 - 340) / 2;
        (cx - pw / 2, 14, pw, 34)
    }

    // ---- trade menu layout (all rects derive from the card) ----
    pub const TRADE_MAX_ROWS: usize = 12;
    /// Extra band under the property rows holding the scroll controls,
    /// present only when at least one column overflows TRADE_MAX_ROWS.
    pub fn trade_extra(rows: usize) -> i64 {
        if rows > TRADE_MAX_ROWS { 26 } else { 0 }
    }
    pub fn trade_card(w: usize, h: usize, rows: usize) -> (i64, i64, i64, i64) {
        let vis = rows.min(TRADE_MAX_ROWS);
        let cw = 680;
        // +30 vs the old height: room for the jail-card stepper row
        let ch = 266 + vis as i64 * 26 + trade_extra(rows);
        ((w as i64 - 340) / 2 - cw / 2, (h as i64 - ch) / 2 - 10, cw, ch)
    }
    /// partner-cycle arrows flanking the subtitle line
    pub fn trade_tgt(w: usize, h: usize, rows: usize, side: i32) -> (i64, i64, i64, i64) {
        let (x, y, rw, _) = trade_card(w, h, rows);
        if side < 0 { (x + 20, y + 50, 30, 24) } else { (x + rw - 50, y + 50, 30, 24) }
    }
    /// property row rect; col 0 = "you give", col 1 = "you get"
    pub fn trade_row(w: usize, h: usize, rows: usize, col: usize, i: usize) -> (i64, i64, i64, i64) {
        let (x, y, _, _) = trade_card(w, h, rows);
        let cx = if col == 0 { x + 16 } else { x + 348 };
        (cx, y + 100 + i as i64 * 26, 316, 24)
    }
    /// cash step buttons; side 0 = cash you add, side 1 = cash partner adds;
    /// plus true = "+" button
    pub fn trade_cash_btn(w: usize, h: usize, rows: usize, side: usize, plus: bool) -> (i64, i64, i64, i64) {
        let (x, y, _, _) = trade_card(w, h, rows);
        let cy = y + 100 + rows.min(TRADE_MAX_ROWS) as i64 * 26 + 10 + trade_extra(rows);
        let cx = if side == 0 { x + 236 } else { x + 568 };
        let bx = if plus { cx + 36 } else { cx };
        (bx, cy, 32, 24)
    }
    /// Get Out of Jail Free steppers, one row below the cash buttons;
    /// side 0 = cards you give, side 1 = cards you request
    pub fn trade_jail_btn(w: usize, h: usize, rows: usize, side: usize, plus: bool) -> (i64, i64, i64, i64) {
        let (x, y, _, _) = trade_card(w, h, rows);
        let jy = y + 100 + rows.min(TRADE_MAX_ROWS) as i64 * 26 + 40 + trade_extra(rows);
        let cx = if side == 0 { x + 236 } else { x + 568 };
        let bx = if plus { cx + 36 } else { cx };
        (bx, jy, 32, 24)
    }
    /// main buttons: setup = PROPOSE / CANCEL; await = ACCEPT / REJECT
    pub fn trade_btn(w: usize, h: usize, rows: usize, which: usize) -> (i64, i64, i64, i64) {
        let (x, y, rw, _) = trade_card(w, h, rows);
        let by = y + 100 + rows.min(TRADE_MAX_ROWS) as i64 * 26 + 78 + trade_extra(rows);
        if which == 0 { (x + rw / 2 - 226, by, 210, 44) } else { (x + rw / 2 + 16, by, 180, 44) }
    }
    /// per-column scroll buttons in the band below the property rows;
    /// which 0 = up arrow, 1 = down arrow. Clicks on a column that does
    /// not overflow are harmless no-ops (the handler clamps).
    pub fn trade_scrollbtn(w: usize, h: usize, rows: usize, col: usize, which: usize) -> (i64, i64, i64, i64) {
        let (x, y, _, _) = trade_card(w, h, rows);
        let sy = y + 100 + TRADE_MAX_ROWS as i64 * 26 + 2;
        let bx = if col == 0 { x + 240 } else { x + 572 };
        if which == 0 { (bx, sy, 32, 22) } else { (bx + 36, sy, 32, 22) }
    }

    pub const MORT_MAX_ROWS: usize = 20;
    pub const BLD_MAX_ROWS: usize = 6;
    pub fn bld_card(w: usize, h: usize, rows: usize) -> (i64, i64, i64, i64) {
        let rh = 118 + rows.min(BLD_MAX_ROWS) as i64 * 34 + 64;
        (w as i64 / 2 - 310, h as i64 / 2 - rh / 2, 620, rh)
    }
    /// (row background, build button, sell button) for build-menu row i
    pub fn bld_rects(i: usize, w: usize, h: usize, rows: usize)
        -> ((i64, i64, i64, i64), (i64, i64, i64, i64), (i64, i64, i64, i64)) {
        let (x, y, rw, _) = bld_card(w, h, rows);
        let row = (x + 14, y + 62 + i as i64 * 34, rw - 28, 30);
        let plus = (row.0 + row.2 - 202, row.1 + 1, 98, 28);
        let sell = (row.0 + row.2 - 100, row.1 + 1, 98, 28);
        (row, plus, sell)
    }
    pub fn bld_close(w: usize, h: usize, rows: usize) -> (i64, i64, i64, i64) {
        let (x, y, rw, rh) = bld_card(w, h, rows);
        (x + rw - 116, y + rh - 44, 100, 30)
    }
    /// list scroll buttons under the rows; which 0 = up, 1 = down
    pub fn bld_scrollbtn(w: usize, h: usize, rows: usize, which: usize) -> (i64, i64, i64, i64) {
        let (x, y, rw, _) = bld_card(w, h, rows);
        let by = y + 62 + BLD_MAX_ROWS as i64 * 34 + 2;
        if which == 0 { (x + rw - 132, by, 52, 26) } else { (x + rw - 72, by, 52, 26) }
    }

    pub fn mort_card(w: usize, _h: usize, rows: usize) -> (i64, i64, i64, i64) {
        let bx = (w as i64 - 340) / 2 - 290;
        let vis = rows.min(MORT_MAX_ROWS);
        let bh = 66 + (vis as i64) * 24 + 62;
        (bx, 60, 580, bh)
    }
    pub fn mort_row(i: usize, w: usize, h: usize, rows: usize) -> (i64, i64, i64, i64) {
        let (x, y, wd, _) = mort_card(w, h, rows);
        (x + 12, y + 58 + i as i64 * 24, wd - 24, 24)
    }
    pub fn mort_btn(which: usize, w: usize, h: usize, rows: usize) -> (i64, i64, i64, i64) {
        let (x, y, wd, bh) = mort_card(w, h, rows);
        if which == 0 { (x + 20, y + bh - 50, 260, 40) } else { (x + wd - 280, y + bh - 50, 260, 40) }
    }

    pub fn go_card(w: usize, h: usize) -> (i64, i64, i64, i64) {
        ((w as i64 / 2 - 300), (h as i64 / 2 - 150), 600, 300)
    }
    pub fn go_btn(which: usize, w: usize, h: usize) -> (i64, i64, i64, i64) {
        let (x, y, _, _) = go_card(w, h);
        if which == 0 { (x + 60, y + 212, 220, 54) } else { (x + 320, y + 212, 220, 54) }
    }

    pub fn hit(mx: i64, my: i64, ctx: &HitCtx) -> IHit {
        if ctx.rules_menu {
            // modal and topmost: only its own rows / DONE answer
            for i in 0..RULES_ROWS {
                let (x, y, rw, rh) = rules_row(i, ctx.w, ctx.h);
                if inr(mx, my, x, y, rw, rh) { return IHit::RulesRow(i); }
            }
            let (x, y, rw, rh) = rules_done(ctx.w, ctx.h);
            if inr(mx, my, x, y, rw, rh) { return IHit::RulesDone; }
            return IHit::None;
        }
        if ctx.net_popup {
            let (x, y, rw, rh) = popup_btn(0, ctx.w, ctx.h);
            if inr(mx, my, x, y, rw, rh) { return IHit::NetPopup(NetPopupAction::Join); }
            let (x, y, rw, rh) = popup_btn(1, ctx.w, ctx.h);
            if inr(mx, my, x, y, rw, rh) { return IHit::NetPopup(NetPopupAction::Later); }
            return IHit::None;
        }
        if ctx.net_panel {
            for (a, x, y, rw, rh, en) in panel_btn_layout(ctx.np_host, ctx.np_started, ctx.np_active, ctx.w, ctx.h) {
                if en && inr(mx, my, x, y, rw, rh) { return IHit::NetPanel(a); }
            }
            return IHit::None;
        }
        if ctx.game_over {
            let (x, y, rw, rh) = go_btn(0, ctx.w, ctx.h);
            if inr(mx, my, x, y, rw, rh) { return IHit::GoNew; }
            let (x, y, rw, rh) = go_btn(1, ctx.w, ctx.h);
            if inr(mx, my, x, y, rw, rh) { return IHit::GoMenu; }
            return IHit::None;
        }
        // the debt banner's DECLARE BANKRUPTCY button sits above the prompt
        // pill; it only exists for the debtor's own seat
        if ctx.debt_banner {
            let (x, y, rw, rh) = debt_bk_btn(ctx.w, ctx.h);
            if inr(mx, my, x, y, rw, rh) { return IHit::DebtBankrupt; }
        }
        // the prompt pill doubles as a ROLL button while it asks for a roll -
        // checked first so a click on the pill never falls through to the board
        if ctx.roll_pill {
            let (x, y, rw, rh) = prompt_pill(ctx.w, ctx.h, &ctx.roll_text);
            if inr(mx, my, x, y, rw, rh) { return IHit::Roll; }
        }
        if ctx.end {
            let (x, y, rw, rh) = end_btn(ctx.w, ctx.h);
            if inr(mx, my, x, y, rw, rh) { return IHit::EndTurn; }
        }
        if ctx.buy {
            let (x, y, rw, rh) = buy_btn(0, ctx.buy_rect);
            if inr(mx, my, x, y, rw, rh) { return IHit::Buy; }
            let (x, y, rw, rh) = buy_btn(1, ctx.buy_rect);
            if inr(mx, my, x, y, rw, rh) { return IHit::Pass; }
            // the buy popup may host a modal menu on top of it (raise cash:
            // mortgage/build/trade while the FOR SALE card is open) - then
            // clicks fall through to that menu instead of being swallowed.
            // With no menu open the popup stays modal FOR THE BOARD, but the
            // deeds panel must remain clickable: short on cash? click a deed
            // -> inspect popup -> MORTGAGE on the fly (the [M]-menu flow the
            // old "... AND n MORE"/raise-money hint promised). The panel sits
            // above/beside the docked card, so these rects never conflict.
            if !ctx.bld && !ctx.mort && !ctx.trade {
                if let Some((x, y, rw, rh)) = ctx.inspect_rect {
                    if ctx.inspect_actions {
                        let (mx0, my0, mw0, mh0) = deed_inspect_mortgage_btn(x, y, rw, rh);
                        if inr(mx, my, mx0, my0, mw0, mh0) { return IHit::InspectMortgage; }
                        let (cx0, cy0, cw0, ch0) = deed_inspect_close_btn(x, y, rw, rh);
                        if inr(mx, my, cx0, cy0, cw0, ch0) { return IHit::InspectClose; }
                    }
                    if inr(mx, my, x, y, rw, rh) { return IHit::DeedInspect; }
                }
                for &(x, y, rw, rh, space) in ctx.deed_rects.iter() {
                    if inr(mx, my, x, y, rw, rh) { return IHit::DeedCard(space); }
                }
                for (i, &(x, y, rw, rh)) in ctx.player_cards.iter().enumerate() {
                    if inr(mx, my, x, y, rw, rh) { return IHit::PlayerCard(i); }
                }
                return IHit::None;
            }
        }
        if ctx.auc {
            // auction panel docks in the same slot as the FOR SALE card;
            // the buttons answer even when it is not (yet) our turn - the
            // caller rejects actions for the wrong seat
            for which in 0..3 {
                let (x, y, rw, rh) = auc_btn(which, ctx.buy_rect);
                if inr(mx, my, x, y, rw, rh) {
                    return match which {
                        0 => IHit::AucBid(10),
                        1 => IHit::AucBid(50),
                        _ => IHit::AucPass,
                    };
                }
            }
        }
        if ctx.bld {
            for i in 0..ctx.bld_rows.min(BLD_MAX_ROWS) {
                let (_row, plus, sell) = bld_rects(i, ctx.w, ctx.h, ctx.bld_rows);
                if inr(mx, my, plus.0, plus.1, plus.2, plus.3) { return IHit::BldPlus(i); }
                if inr(mx, my, sell.0, sell.1, sell.2, sell.3) { return IHit::BldSell(i); }
            }
            // scroll buttons only exist when the list actually overflows;
            // guarding here avoids phantom clicks on the empty space below
            // a short list
            if ctx.bld_rows > BLD_MAX_ROWS {
                for which in 0..2 {
                    let (bx, by, bw, bh) = bld_scrollbtn(ctx.w, ctx.h, ctx.bld_rows, which);
                    if inr(mx, my, bx, by, bw, bh) {
                        return if which == 0 { IHit::BldUp } else { IHit::BldDown };
                    }
                }
            }
            let (cx, cy, cw, ch) = bld_close(ctx.w, ctx.h, ctx.bld_rows);
            if inr(mx, my, cx, cy, cw, ch) { return IHit::BldClose; }
            return IHit::None;
        }
        if ctx.mort {
            for i in 0..ctx.mort_rows.min(MORT_MAX_ROWS) {
                let (x, y, rw, rh) = mort_row(i, ctx.w, ctx.h, ctx.mort_rows);
                if inr(mx, my, x, y, rw, rh) { return IHit::MortRow(i); }
            }
            let (x, y, rw, rh) = mort_btn(0, ctx.w, ctx.h, ctx.mort_rows);
            if inr(mx, my, x, y, rw, rh) { return IHit::MortMort; }
            let (x, y, rw, rh) = mort_btn(1, ctx.w, ctx.h, ctx.mort_rows);
            if inr(mx, my, x,y, rw, rh) { return IHit::MortUnmort; }
            return IHit::None;
        }
        if ctx.trade {
            let rows = ctx.trade_rows;
            if ctx.trade_await {
                let (x, y, rw, rh) = trade_btn(ctx.w, ctx.h, rows, 0);
                if inr(mx, my, x, y, rw, rh) { return IHit::TradeAccept; }
                let (x, y, rw, rh) = trade_btn(ctx.w, ctx.h, rows, 1);
                if inr(mx, my, x, y, rw, rh) { return IHit::TradeReject; }
                return IHit::None;
            }
            // scroll arrows first (they sit in the band below the rows and
            // are only drawn when a column overflows; a click on the other
            // column's invisible button clamps to a no-op in the handler)
            if rows > TRADE_MAX_ROWS {
                for col in 0..2 {
                    for which in 0..2 {
                        let (x, y, rw, rh) = trade_scrollbtn(ctx.w, ctx.h, rows, col, which);
                        if inr(mx, my, x, y, rw, rh) { return IHit::TradeScroll(col, if which == 0 { -1 } else { 1 }); }
                    }
                }
            }
            for i in 0..rows.min(TRADE_MAX_ROWS) {
                let (x, y, rw, rh) = trade_row(ctx.w, ctx.h, rows, 0, i);
                if inr(mx, my, x, y, rw, rh) { return IHit::TradeChip(false, i); }
                let (x, y, rw, rh) = trade_row(ctx.w, ctx.h, rows, 1, i);
                if inr(mx, my, x, y, rw, rh) { return IHit::TradeChip(true, i); }
            }
            for side in 0..2 {
                let (x, y, rw, rh) = trade_cash_btn(ctx.w, ctx.h, rows, side, false);
                if inr(mx, my, x, y, rw, rh) { return IHit::TradeCash(side, -1); }
                let (x, y, rw, rh) = trade_cash_btn(ctx.w, ctx.h, rows, side, true);
                if inr(mx, my, x, y, rw, rh) { return IHit::TradeCash(side, 1); }
                let (x, y, rw, rh) = trade_jail_btn(ctx.w, ctx.h, rows, side, false);
                if inr(mx, my, x, y, rw, rh) { return IHit::TradeJail(side, -1); }
                let (x, y, rw, rh) = trade_jail_btn(ctx.w, ctx.h, rows, side, true);
                if inr(mx, my, x, y, rw, rh) { return IHit::TradeJail(side, 1); }
            }
            let (x, y, rw, rh) = trade_tgt(ctx.w, ctx.h, rows, -1);
            if inr(mx, my, x, y, rw, rh) { return IHit::TradeTgt(-1); }
            let (x, y, rw, rh) = trade_tgt(ctx.w, ctx.h, rows, 1);
            if inr(mx, my, x, y, rw, rh) { return IHit::TradeTgt(1); }
            let (x, y, rw, rh) = trade_btn(ctx.w, ctx.h, rows, 0);
            if inr(mx, my, x, y, rw, rh) { return IHit::TradePropose; }
            let (x, y, rw, rh) = trade_btn(ctx.w, ctx.h, rows, 1);
            if inr(mx, my, x, y, rw, rh) { return IHit::TradeCancel; }
            return IHit::None; // modal: swallow everything else
        }
        // deeds panel + inspect popup: never modal themselves, but checked
        // after every modal menu so a click can never fall through an open
        // menu onto the panel underneath
        if let Some((x, y, rw, rh)) = ctx.inspect_rect {
            // the card itself dismisses; the two buttons sit below it
            if ctx.inspect_actions {
                let (mx0, my0, mw0, mh0) = deed_inspect_mortgage_btn(x, y, rw, rh);
                if inr(mx, my, mx0, my0, mw0, mh0) { return IHit::InspectMortgage; }
                let (cx0, cy0, cw0, ch0) = deed_inspect_close_btn(x, y, rw, rh);
                if inr(mx, my, cx0, cy0, cw0, ch0) { return IHit::InspectClose; }
            }
            if inr(mx, my, x, y, rw, rh) { return IHit::DeedInspect; }
        }
        for &(x, y, rw, rh, space) in ctx.deed_rects.iter() {
            if inr(mx, my, x, y, rw, rh) { return IHit::DeedCard(space); }
        }
        for (i, &(x, y, rw, rh)) in ctx.player_cards.iter().enumerate() {
            if inr(mx, my, x, y, rw, rh) { return IHit::PlayerCard(i); }
        }
        let (x, y, rw, rh) = opt_pill(ctx.h);
        if inr(mx, my, x, y, rw, rh) { return IHit::OptPill; }
        if ctx.opt_open {
            for i in 0..OPT_ITEMS {
                let (x, y, rw, rh) = opt_item(i, ctx.h);
                if inr(mx, my, x, y, rw, rh) { return IHit::Opt(i); }
            }
        }
        IHit::None
    }
}

fn text_shadow(fb: &mut [u32], w: usize, h: usize, x: i64, y: i64, s: &str, scale: u32, col: u32) {
    font::draw_text(fb, w, h, (x + 2) as u32, (y + 2) as u32, s, scale, rgb(5, 8, 16));
    font::draw_text(fb, w, h, x as u32, y as u32, s, scale, col);
}

fn text_center_shadow(fb: &mut [u32], w: usize, h: usize, cx: i64, y: i64, s: &str, scale: u32, col: u32) {
    let tw = s.len() as i64 * 6 * scale as i64 - scale as i64;
    let x = cx - tw / 2;
    text_shadow(fb, w, h, x, y, s, scale, col);
}

pub fn draw_setup(
    fb: &mut [u32], w: usize, h: usize,
    count: usize, kinds: &[Kind; 4], sel: usize,
    lang: crate::game::Language, hover: Hit, t: f32, net_connected: bool,
) {
    dim_screen(fb, w, h, 3, rgb(8, 11, 22));

    // ---------- main glass card ----------
    let cx0 = layout::MX0 - 24;
    let cy0 = 64;
    let cw = (layout::MX1 - layout::MX0) + 48;
    let ch = layout::card_h(count);
    // drop shadow
    for s in (0..10).rev() {
        gloss_rect(fb, w, h, cx0 - s, cy0 - s + 4, cw + 2 * s, ch + 2 * s, 22 + s,
            rgb(0, 0, 0), rgb(0, 0, 0), rgb(0, 0, 0));
    }
    // glass body (vertical navy gradient)
    gloss_rect(fb, w, h, cx0, cy0, cw, ch, 22, CARD_TOP, CARD_BOT, CARD_EDGE);
    // top highlight line (glass edge)
    fill_rect(fb, w, h, cx0 + 22, cy0 + 1, cw - 44, 1, rgb(150, 180, 230));
    // red MONOPOLY accent bar near the top of the card (above the title, no overlap)
    gloss_rect(fb, w, h, cx0 + 24, cy0 + 14, cw - 48, 5, 2, rgb(230, 60, 55), rgb(150, 20, 25), rgb(0, 0, 0));
    // gold corner brackets - classic tray look
    brackets(fb, w, h, cx0, cy0, cw, ch);

    // ---------- title with gold gradient ----------
    title_gradient(fb, w, h, (layout::MX0 + layout::MX1) / 2, 92, "MONOPOLY 3D", 6);
    // soft shadow under title
    font::draw_text_center(fb, w, h, ((layout::MX0 + layout::MX1) / 2) as u32, (92 + 7 * 6 + 8) as u32,
        "THE CLASSIC PROPERTY GAME", 2, rgb(160, 175, 210));

    // ---------- player count ----------
    text_shadow(fb, w, h, layout::MX0 + 24, 196, "PLAYERS", 2, rgb(170, 185, 215));
    for i in 2..=4 {
        let (x, y, w2, h2) = layout::chip(i);
        let is_sel = i == count;
        let hov = hover == Hit::Count(i);
        let (top, bot, brd, txt) = if is_sel {
            (rgb(90, 150, 255), rgb(30, 70, 190), rgb(160, 200, 255), rgb(255, 255, 255))
        } else if hov {
            (rgb(88, 110, 158), rgb(38, 50, 80), rgb(160, 190, 240), rgb(240, 244, 252))
        } else {
            (rgb(46, 58, 88), rgb(22, 28, 46), rgb(70, 90, 130), rgb(180, 190, 210))
        };
        gloss_rect(fb, w, h, x, y, w2, h2, 10, top, bot, brd);
        text_center_shadow(fb, w, h, x + w2 / 2, y + (h2 - 7 * 4) / 2, &format!("{}", i), 4, txt);
    }

    // ---------- player rows ----------
    for i in 0..count {
        let (x, y, w2, h2) = layout::row(i);
        let active = i == sel;
        let hov = matches!(hover, Hit::Row(j) | Hit::Pill(j) if j == i);
        let (top, bot) = if active {
            (rgb(52, 70, 112), rgb(26, 36, 62))
        } else if hov {
            (rgb(50, 66, 104), rgb(24, 32, 54))
        } else {
            (rgb(30, 40, 66), rgb(15, 20, 36))
        };
        gloss_rect(fb, w, h, x, y, w2, h2, 12, top, bot, if active { GOLD } else { rgb(70, 90, 130) });

        // gold selection arrow pointing at the row
        if active {
            let ay = y + h2 / 2;
            for k in 0..9 {
                fill_rect(fb, w, h, x - 20 + k, ay - k, 1, 2 * k + 1, GOLD);
            }
            fill_rect(fb, w, h, x - 11, ay - 9, 1, 19, GOLD);
        }

        // token chip: glossy color ball
        let c = PLAYER_COLORS[i];
        let bx = x + 16;
        let by = y + (h2 - 44) / 2;
        for py2 in 0..44 {
            let vy = py2 as f32 / 43.0;
            let sheen = if vy < 0.4 { 0.55 * (1.0 - vy / 0.4) } else { 0.0 };
            let base = mix(rgb(c.0, c.1, c.2), rgb(c.0 / 3, c.1 / 3, c.2 / 3), vy);
            let col = mix(base, rgb(255, 255, 255), sheen);
            // sphere profile
            let half = 22.0 * (1.0 - (vy * 2.0 - 1.0) * (vy * 2.0 - 1.0)).max(0.0).sqrt();
            let x0 = (bx as f32 + 22.0 - half).round() as i64;
            let x1 = (bx as f32 + 22.0 + half).round() as i64;
            for px in x0..x1 {
                fill_rect(fb, w, h, px, by + py2, 1, 1, col);
            }
        }

        text_shadow(fb, w, h, x + 72, y + 12, &format!("PLAYER {}", i + 1), 2, rgb(240, 242, 250));
        // small subtitle per kind
        let sub = match kinds[i] { Kind::Human => "A HUMAN PLAYER", Kind::Ai => "PLAYED BY THE COMPUTER" };
        text_shadow(fb, w, h, x + 72, y + 38, sub, 1, rgb(140, 152, 180));

        // HUMAN / COMPUTER pill
        let (px2, py3, pw, ph) = layout::pill(i);
        let hovp = hover == Hit::Pill(i);
        let k = kinds[i];
        let (top, bot, brd) = match k {
            Kind::Human => (rgb(90, 200, 120), rgb(28, 110, 55), rgb(150, 240, 170)),
            Kind::Ai => (rgb(250, 170, 70), rgb(170, 80, 20), rgb(255, 210, 140)),
        };
        let (top, bot, brd) = if hovp { (mix(top, rgb(255,255,255), 0.25), bot, mix(brd, rgb(255,255,255), 0.3)) } else { (top, bot, brd) };
        gloss_rect(fb, w, h, px2, py3, pw, ph, 12, top, bot, brd);
        let label = match k { Kind::Human => "< HUMAN >", Kind::Ai => "< COMPUTER >" };
        text_center_shadow(fb, w, h, px2 + pw / 2, py3 + (ph - 21) / 2, label, 3, rgb(255, 255, 255));
    }

    // ---------- language row ----------
    text_shadow(fb, w, h, layout::MX0 + 24, layout::rows_end(count) + 6, "LANGUAGE", 2, rgb(170, 185, 215));
    let lang_order = [crate::game::Language::English, crate::game::Language::Dutch, crate::game::Language::British, crate::game::Language::German];
    for (li, &l) in lang_order.iter().enumerate() {
        let (x, y, w2, h2) = layout::lang(li, count);
        let is_sel = l == lang;
        let hov = hover == Hit::Lang(li);
        let (top, bot, brd, txt) = if is_sel {
            (rgb(230, 70, 65), rgb(140, 25, 30), rgb(255, 170, 150), rgb(255, 255, 255))
        } else if hov {
            (rgb(88, 110, 158), rgb(38, 50, 80), rgb(160, 190, 240), rgb(240, 244, 252))
        } else {
            (rgb(46, 58, 88), rgb(22, 28, 46), rgb(70, 90, 130), rgb(180, 190, 210))
        };
        gloss_rect(fb, w, h, x, y, w2, h2, 10, top, bot, brd);
        let code = l.name();
        text_center_shadow(fb, w, h, x + w2 / 2, y + (h2 - 21) / 2, code, 3, txt);
    }

    // ---------- NETWORK button ----------
    {
        let (x, y, w2, h2) = layout::netbtn(count);
        let hov = hover == Hit::Net;
        let (top, bot, brd) = if net_connected {
            if hov { (rgb(80, 210, 130), rgb(25, 130, 70), rgb(170, 250, 200)) }
            else { (rgb(50, 170, 100), rgb(18, 100, 55), rgb(130, 220, 170)) }
        } else if hov {
            (rgb(88, 110, 158), rgb(38, 50, 80), rgb(160, 190, 240))
        } else {
            (rgb(46, 58, 88), rgb(22, 28, 46), rgb(70, 90, 130))
        };
        gloss_rect(fb, w, h, x, y, w2, h2, 10, top, bot, brd);
        text_center_shadow(fb, w, h, x + w2 / 2, y + (h2 - 14) / 2, "NETWORK", 2, rgb(240, 244, 252));
        if net_connected {
            fill_rect(fb, w, h, x + 8, y + 8, 6, 6, rgb(120, 255, 160));
        }
    }

    // ---------- HOUSE RULES button ----------
    {
        let (x, y, w2, h2) = layout::rulesbtn(count);
        let hov = hover == Hit::Rules;
        let (top, bot, brd) = if hov {
            (rgb(88, 110, 158), rgb(38, 50, 80), rgb(160, 190, 240))
        } else {
            (rgb(46, 58, 88), rgb(22, 28, 46), rgb(70, 90, 130))
        };
        gloss_rect(fb, w, h, x, y, w2, h2, 10, top, bot, brd);
        text_center_shadow(fb, w, h, x + w2 / 2, y + (h2 - 14) / 2, "RULES", 2, rgb(240, 244, 252));
    }

    // ---------- START button (pulsing) ----------
    {
        let (x, y, w2, h2) = layout::start(count);
        let hov = hover == Hit::Start;
        let pulse = 0.5 + 0.5 * (t * 2.4).sin();
        let base_top = if hov { rgb(120, 230, 140) } else { mix(rgb(70, 190, 95), rgb(100, 220, 120), pulse * 0.5) };
        let base_bot = if hov { rgb(35, 130, 70) } else { rgb(20, 110, 55) };
        // glow under the button
        for s in (0..6).rev() {
            gloss_rect(fb, w, h, x - s, y - s, w2 + 2 * s, h2 + 2 * s, 16 + s,
                rgb(20, 60, 30), rgb(20, 60, 30), rgb(20, 60, 30));
        }
        gloss_rect(fb, w, h, x, y, w2, h2, 14, base_top, base_bot, rgb(200, 255, 210));
        text_center_shadow(fb, w, h, x + w2 / 2, y + (h2 - 28) / 2, "START GAME", 4, rgb(255, 255, 255));
    }

    // ---------- footer hints ----------
    text_center_shadow(fb, w, h, (layout::MX0 + layout::MX1) / 2, layout::rows_end(count) + 160,
        "MOUSE OR ARROWS TO CHOOSE - ENTER STARTS", 1, rgb(130, 145, 175));
}

// ================= property deeds (stacked title-deed cards) =================

/// Sort key for the deed stack: the eight colour groups in board order,
/// then railroads, then utilities.
fn deed_rank(i: usize) -> u8 {
    use crate::game::{Group, TileKind};
    let t = &crate::game::BOARD[i];
    match t.group {
        Some(Group::Brown) => 0,
        Some(Group::LightBlue) => 1,
        Some(Group::Pink) => 2,
        Some(Group::Orange) => 3,
        Some(Group::Red) => 4,
        Some(Group::Yellow) => 5,
        Some(Group::Green) => 6,
        Some(Group::DarkBlue) => 7,
        None => match t.kind {
            TileKind::Railroad => 8,
            TileKind::Utility => 9,
            _ => 10,
        },
    }
}

/// Blit one embedded title-deed card image (generated by gen_deeds.py:
/// classic 320x480 cream card, current language) at (x,y); `angle` rotates
/// it around its centre for the fan stacking in the deeds panel. Falls back
/// to a flat group-colour card if an asset were ever missing (the cards are
/// embedded at compile time, so this should never trigger).
fn deed_card_img(fb: &mut [u32], w: usize, h: usize, x: i64, y: i64, wd: i64, ht: i64,
                 space: usize, g: &Game, angle: f32) {
    use crate::game::TileKind;
    if let Some(px) = crate::deeds::get(crate::deeds::lang_idx(&g.language), space as u16,
                                        wd as u16, ht as u16) {
        crate::deeds::blit(fb, w, h, x, y, &px, wd as u16, ht as u16, angle, 1.0);
        return;
    }
    let t = &crate::game::BOARD[space];
    let band = match t.kind {
        TileKind::Property => t.group.map(|gr| gr.color()).unwrap_or((150, 150, 155)),
        TileKind::Railroad => (104, 110, 122),
        TileKind::Utility => (168, 178, 190),
        _ => (140, 145, 155),
    };
    gloss_rect(fb, w, h, x, y, wd, ht, 3,
        rgb(243, 240, 230), rgb(214, 211, 200), rgb(22, 24, 32));
    let bh = (ht * 2) / 5;
    fill_rect(fb, w, h, x + 1, y + 1, wd - 2, bh, rgb(band.0, band.1, band.2));
}

/// Fan offsets for a stacked group of cards in the deeds panel (user's
/// spec). Every card of the group sits in the SAME fixed spot, but is
/// shifted and rotated around its own centre so the cards fan out like
/// real cards lying on a table:
///   1 card:  upright, no shift
///   2 cards: first -18 degrees, pushed left;  second +18 degrees, right
///   3 cards: -25 / upright / +25 degrees, pushed left / centre / right
/// Cards are drawn in order, so the LAST (highest) card ends up on top,
/// partly covering the earlier ones.

/// Source rect (in the 320x480 master card) holding ONLY the big pictogram
/// of railroad (locomotive) and utility (bulb / tap) cards, so the panel
/// shows one clean icon instead of the whole card with its rent table
/// (which read as a second train / second bulb at pictogram size). None
/// for every other card: those keep the full-card pictogram.
fn deed_icon_crop(space: u16) -> Option<(i64, i64, i64, i64)> {
    use crate::game::{BOARD, TileKind};
    match BOARD.get(space as usize)?.kind {
        TileKind::Railroad => Some((18, 6, 302, 136)), // locomotive block only
        TileKind::Utility => {
            // electric company: bulb (space 12); water works: tap incl. the
            // falling drops (space 28) - the drops reach y~153, keep them in
            if space == 28 { Some((24, 8, 296, 162)) } else { Some((54, 6, 266, 140)) }
        }
        _ => None,
    }
}

/// Cream card-face colour (matches gen_deeds.py CREAM) for the pictogram
/// cards of the railroads / utilities.
const CREAM_R: u8 = 243;
const CREAM_G: u8 = 240;
const CREAM_B: u8 = 230;

// Scratch framebuffer for compositing one rotated card together with its
// state marks (houses / hotel / mortgage) before the blit, so the marks
// stay glued to the card instead of floating over it. Sized once at the
// largest card the panel needs; reused for every card of every frame.
thread_local! {
    static SCRATCH: std::cell::RefCell<Vec<u32>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Draw one owned deed card into the deeds panel at slot (x, y) with size
/// (cw, ch). `angle` is the card's own fan rotation around its centre
/// (user's spec: -18/+18 for two cards, -25/0/+25 for three, last on top);
/// `dx`/`dy` shift the card so a group can fan its cards side by side while
/// every card still occupies its own spot. Railroad and utility cards draw
/// just their big pictogram (deed_icon_crop) on the cream card instead of
/// the whole print, so they never read as "two trains". Overlapped cards
/// get a crisp offset shadow + dark outline so the fan reads as separate
/// pieces; unrotated single cards are drawn directly.
fn draw_panel_card(fb: &mut [u32], w: usize, h: usize, x: i64, y: i64,
                   cw: i64, ch: i64, space: usize, g: &Game, angle: f32,
                   dx: i64, dy: i64) {
    let plain = angle.abs() < 0.05;
    let crop = deed_icon_crop(space as u16);
    if plain && crop.is_none() {
        deed_card_img(fb, w, h, x, y, cw, ch, space, g, 0.0);
        deed_state_marks(fb, w, h, x, y, cw, ch, space, g);
        return;
    }
    SCRATCH.with(|s| {
        let mut buf = s.borrow_mut();
        if buf.len() < (cw * ch) as usize {
            buf.resize((cw * ch) as usize, 0xFF00_0000);
        }
        buf.fill(0xFF00_0000);
        let bw = &mut buf[..(cw * ch) as usize];
        match crop {
            Some((sx0, sy0, sx1, sy1)) => {
                // pictogram card: cream face, then the big icon crop box-
                // downscaled (get_crop) to fit cw x ch, aspect preserved,
                // centred - never blitted at native size (that showed only a
                // corner of the print: the "two trains" bug)
                for p in bw.iter_mut() {
                    *p = 0xFF00_0000 | rgb(CREAM_R, CREAM_G, CREAM_B);
                }
                let (kw, kh) = ((sx1 - sx0) as f32, (sy1 - sy0) as f32);
                let (dw, dh) = if cw as f32 / ch as f32 > kw / kh {
                    (ch as f32 * kw / kh, ch as f32)
                } else {
                    (cw as f32, cw as f32 * kh / kw)
                };
                let (dw, dh) = (dw as u16, dh as u16);
                crate::deeds::get_crop(crate::deeds::lang_idx(&g.language), space as u16,
                                       sx0 as u16, sy0 as u16, sx1 as u16, sy1 as u16, dw, dh)
                    .map(|px| crate::deeds::blit(bw, cw as usize, ch as usize,
                                                 ((cw - dw as i64) / 2).max(0),
                                                 ((ch - dh as i64) / 2).max(0),
                                                 &px, dw, dh, 0.0, 1.0));
            }
            None => deed_card_img(bw, cw as usize, ch as usize, 0, 0, cw, ch, space, g, 0.0),
        }
        deed_state_marks(bw, cw as usize, ch as usize, 0, 0, cw, ch, space, g);
        let (x, y) = (x + dx, y + dy);
        // crisp offset shadow (two passes) so overlapping fan cards read as
        // separate pieces without smudging the panel behind them
        let black = vec![0xFF10_1014u32; (cw * ch) as usize];
        crate::deeds::blit(fb, w, h, x + 1, y + 2, &black, cw as u16, ch as u16, angle, 0.45);
        crate::deeds::blit(fb, w, h, x + 2, y + 3, &black, cw as u16, ch as u16, angle, 0.30);
        // the card itself with a dark 1px outline
        crate::deeds::blit_ex(fb, w, h, x, y, bw, cw as u16, ch as u16, angle, 1.0,
                              Some(rgb(30, 30, 34)));
    });
}

/// Houses / hotel / mortgage marks on a (small) deed card. The colour band
/// of the classic card covers the top ~17% (y 16..100 of 480); houses are
/// green pips just below it, a hotel a red bar, and a mortgage a red
/// diagonal stripe across the whole card. Drawn into whatever buffer is
/// passed, so it can be composited with the card before rotation.
fn deed_state_marks(fb: &mut [u32], w: usize, h: usize, x: i64, y: i64,
                    wd: i64, ht: i64, space: usize, g: &Game) {
    if g.mortgaged[space] {
        // red diagonal stripe, 2px thick, corner to corner
        let red = rgb(205, 45, 40);
        for i in 0..wd {
            let yy = y + (i * ht) / wd.max(1);
            fill_rect(fb, w, h, x + i, yy, 1, 2, red);
            fill_rect(fb, w, h, x + i, yy + 2, 1, 1, rgb(120, 20, 18));
        }
        return;
    }
    let hs = g.houses[space];
    let bh = ((ht * 84) / 480).max(5); // colour band height on the small card
    if hs == 5 {
        // hotel: red bar centred just below the band
        let bw = (wd - 10).max(6);
        let bx = x + (wd - bw) / 2;
        let by = y + bh + 1;
        fill_rect(fb, w, h, bx - 1, by - 1, bw + 2, 5, rgb(60, 10, 10));
        fill_rect(fb, w, h, bx, by, bw, 3, rgb(205, 32, 32));
    } else if hs > 0 {
        // houses: green pips centred just below the band
        let ps = (wd / 8).clamp(3, 5);
        let gap = 2;
        let total = hs as i64 * ps + (hs as i64 - 1) * gap;
        let mut px = x + (wd - total) / 2;
        let py = y + bh + 1;
        for _ in 0..hs {
            fill_rect(fb, w, h, px - 1, py - 1, ps + 2, ps + 2, rgb(10, 40, 12));
            fill_rect(fb, w, h, px, py, ps, ps, rgb(30, 160, 60));
            px += ps + gap;
        }
    }
}

/// One clickable deed card in the deeds panel: the unrotated card box (a
/// fan always fits inside its column, so the box is a safe hit target)
/// plus the card's fan angle and board space.
#[derive(Clone, Copy)]
pub struct DeedRect {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
    pub space: usize,
    pub ang: f32,
}

/// Full geometry of one owner's deeds panel. Computed by
/// `deed_panel_layout` and shared by the draw code (`draw_deed_grid`) and
/// the mouse hit test (`HitCtx.deed_rects`), so painted cards and click
/// targets can never drift apart.
pub struct DeedPanelLayout {
    pub owner: usize,
    /// Clickable owned cards (streets, stations, utilities), with fan angle.
    pub cards: Vec<DeedRect>,
    /// Empty group placeholders (full column width), not clickable.
    pub slots: Vec<(i64, i64, i64, i64)>,
    /// Kept Get Out of Jail Free cards (x, y, w, h), not clickable.
    pub jails: Vec<(i64, i64, i64, i64)>,
    /// Section start y (divider + label row) and end y (caller continues).
    pub y: i64,
    pub end_y: i64,
}

/// Right-panel geometry shared by draw + hit test:
/// (inner x, top y, panel width, panel height).
pub fn panel_geom(w: usize, h: usize) -> (i64, i64, i64, i64) {
    ((w as i64) - 340, 10, 330, h as i64 - 20)
}

/// Rect of player card `i` in the right panel at its NAIVE stacked
/// position (compact 42px card, 48px apart). Only correct for players at
/// or above the top of the panel - use `player_card_rects` for hit tests,
/// which accounts for the deed panel shifting cards down.
pub fn player_card_rect(w: usize, h: usize, i: usize) -> (i64, i64, i64, i64) {
    let (px, py, pw, _) = panel_geom(w, h);
    (px + 12, py + 56 + i as i64 * 48, pw - 24, 42)
}

/// Clickable player card rects for the right panel, matching where the
/// cards are ACTUALLY drawn: the deeds panel is inserted right below the
/// viewed player's card, so every card under it is shifted down by the
/// panel's height. Without this, click targets for the other players sit
/// on top of the deed grid instead of on their cards (the reported
/// "can't click other players" bug).
pub fn player_card_rects(g: &Game, grid_owner: usize, w: usize, h: usize) -> Vec<(i64, i64, i64, i64)> {
    let (px, py, pw, _) = panel_geom(w, h);
    // at game over the deeds panel is not drawn, so no card is shifted
    let layout = if g.phase == Phase::GameOver {
        None
    } else {
        Some(deed_panel_layout(g, grid_owner, w, h))
    };
    (0..g.players.len()).map(|i| {
        let y = match (&layout, grid_owner) {
            (Some(lay), go) if i > go => {
                // below the panel: the draw loop continues at the panel's end y
                lay.end_y + (i as i64 - go as i64 - 1) * 48
            }
            _ => py + 56 + i as i64 * 48, // naive stack (above/at the panel)
        };
        (px + 12, y, pw - 24, 42)
    }).collect()
}

/// Rect of the big left-side deed inspect popup. The card keeps its 2:3
/// proportion (320x480) but shrinks on short windows so the MORTGAGE/CLOSE
/// buttons below it (52px) always stay on screen.
pub fn deed_inspect_rect(_w: usize, h: usize) -> (i64, i64, i64, i64) {
    let chh = 480i64.min((h as i64) - 20 - 62); // room for buttons + margins
    let chh = chh.max(240);
    let cw = chh * 2 / 3;
    (20, ((h as i64) - chh) / 2, cw, chh)
}

/// The MORTGAGE button under the inspect popup card (left half).
pub fn deed_inspect_mortgage_btn(x: i64, y: i64, cw: i64, _ch: i64) -> (i64, i64, i64, i64) {
    (x + 8, y + _ch + 10, (cw - 24) / 2, 42)
}
/// The CLOSE button under the inspect popup card (right half).
pub fn deed_inspect_close_btn(x: i64, y: i64, cw: i64, ch: i64) -> (i64, i64, i64, i64) {
    (x + 16 + (cw - 24) / 2, y + ch + 10, (cw - 24) / 2, 42)
}

/// The deeds panel of one player, right below their player card:
///  - a 2x4 grid of the eight colour groups (columns touch, gap 1: "no
///    space between them"). Each deed keeps its OWN fixed slot inside the
///    group placeholder, in the order the streets appear on the board:
///    first slot = bottom of the stack, last = top (always fully visible).
///    Only the first and last slot are tilted (-18/+18 for the two-deed
///    groups, -25/0/+25 for the three-deed groups), the middle sits
///    straight up - and a bought card keeps its slot tilt even when it is
///    the only one of the group owned. Card size is solved so a full fan
///    fits inside its column: colour groups never overlap, only deeds of
///    the same group do;
///  - then the four stations (not grouped, centred, spaced, pictogram),
///    then the two utilities (pictogram) and kept Get Out of Jail cards.
///
/// Pure geometry: every owned deed gets a DeedRect (click target), every
/// empty spot a slot rect. Draw code and hit test both consume this.
pub fn deed_panel_layout(g: &Game, owner: usize, w: usize, h: usize) -> DeedPanelLayout {
    use crate::game::TileKind;
    let (px, py, pw, ph) = panel_geom(w, h);
    let ix = px + 12;
    let iw = pw - 24;
    let y0 = player_card_rect(w, h, owner).1 + 42 + 6; // right below owner's card
    let maxh = (py + ph - 12 - 68 - 96) - y0;
    let gap = 1i64; // columns touch: "barely any / no space between them"
    // ---- sizing: a 2x4 street grid. A card rotated by `a` grows to
    // (cw*cos a + ch*sin a) wide and (cw*sin a + ch*cos a) tall, so the
    // card size is solved such that a FULL three-card fan (+/-25 degrees)
    // fits inside its column: colour groups never overlap, only deeds of
    // the same group do (user spec). The card keeps the 2:3 proportion. ----
    let slot_w = (iw - 3 * gap) / 4; // one colour-group column
    let c25 = 25f32.to_radians().cos();
    let s25 = 25f32.to_radians().sin();
    let c18 = 18f32.to_radians().cos();
    let s18 = 18f32.to_radians().sin();
    let vgap = 3i64;
    // rotated-card height for a card of height ch (cw = 2/3 ch)
    let rot_h = |ch: f32| (ch * 2.0 / 3.0) * s25 + ch * c25;
    // height budget: label(23) + two street blocks (rotated height each)
    // + vgap + stations row + 4 + utilities row + 6 bottom margin
    let ch_h = ((maxh - 40) as f32) / (2.0 * rot_h(1.0) + 2.0);
    // width budget: three-card fan step stays >= cw/3 so the fan reads as
    // a fan: 2*step + rotW <= slot_w  =>  ch <= slot_w / (2c25/3 + s25 + 4/9)
    let ch_w = slot_w as f32 / ((c25 * 2.0 / 3.0) + s25 + 4.0 / 9.0);
    let ch = (ch_h.min(ch_w).floor() as i64).clamp(24, 72);
    let cw = ch * 2 / 3;
    let rotw = ((cw as f32 * c25 + ch as f32 * s25).ceil()) as i64;
    let rotw18 = ((cw as f32 * c18 + ch as f32 * s18).ceil()) as i64;
    let roth = (rot_h(ch as f32).ceil()) as i64;
    // fan steps: a three-card fan spans exactly the column; a two-card fan
    // spreads up to 0.6*cw (readable overlap, still inside the column)
    let step3 = ((slot_w - rotw) / 2).max(1);
    let step2 = (slot_w - rotw18).min(6 * cw / 10).max(1);
    let col_x = |col: i64| ix + col * (slot_w + gap);
    let mut cards: Vec<DeedRect> = Vec::new();
    let mut slots: Vec<(i64, i64, i64, i64)> = Vec::new();
    let mut jails: Vec<(i64, i64, i64, i64)> = Vec::new();
    // ---- 2x4 street grid: eight groups in board order. Each deed keeps
    // its OWN fixed slot in the group placeholder, ordered by how the
    // streets appear on the board: first slot = bottom of the stack, last
    // = top (always fully visible). Only the first and last slot are
    // tilted (-18/+18 two-deed groups, -25/0/+25 three-deed groups), the
    // middle sits straight up - and a bought card keeps its slot tilt even
    // when it is the only one of the group owned (user spec). ----
    for row in 0..2i64 {
        for col in 0..4i64 {
            let rank = row * 4 + col;
            let all: Vec<usize> = (0..40)
                .filter(|&s| crate::game::BOARD[s].group.is_some()
                    && deed_rank(s) as i64 == rank)
                .collect();
            let gsz = all.len() as i64; // 2 (brown, dark blue) or 3
            let yy = y0 + 23 + row * (roth + vgap) + (roth - ch) / 2;
            if !all.iter().any(|&s| g.owner[s] == Some(owner)) {
                // empty placeholder: the full column width, so the group's
                // spot is visible from turn one
                slots.push((col_x(col), yy, slot_w, ch));
                continue;
            }
            let (a0, da, step) = if gsz <= 2 {
                (-18.0f32, 36.0f32, step2)
            } else {
                (-25.0f32, 25.0f32, step3)
            };
            // The SLOT index within the FULL group decides tilt and spot -
            // not the order among the owned ones. A card keeps its own
            // fixed spot (first tilts left, last tilts right, middle sits
            // straight) no matter which of the group are owned (bug fix:
            // "all tilted left regardless of position").
            for (slot, &s) in all.iter().enumerate() {
                if g.owner[s] != Some(owner) {
                    continue;
                }
                let ang = a0 + da * slot as f32;
                let off = ((slot as f32 - (gsz - 1) as f32 / 2.0) * step as f32).round() as i64;
                let x = col_x(col) + (slot_w - cw) / 2 + off;
                cards.push(DeedRect { x, y: yy, w: cw, h: ch, space: s, ang });
            }
        }
    }
    let mut ry = y0 + 23 + 2 * roth + vgap + 4; // stations row top
    // ---- stations: four cards centred with even spacing, pictogram,
    // upright, no fan (user spec: not grouped) ----
    let rails: Vec<usize> = (0..40)
        .filter(|&s| g.owner[s] == Some(owner) && crate::game::BOARD[s].kind == TileKind::Railroad)
        .collect();
    let sgap = ((iw - 4 * cw) / 5).max(gap);
    for k in 0..4i64 {
        let x = ix + sgap + k * (cw + sgap);
        match rails.get(k as usize) {
            Some(&s) => cards.push(DeedRect { x, y: ry, w: cw, h: ch, space: s, ang: 0.0 }),
            None => slots.push((x, ry, cw, ch)),
        }
    }
    ry += ch + 4;
    // ---- utilities (pictogram) + kept Get Out of Jail cards: four fixed
    // spots, same centred layout as the station row ----
    let utils: Vec<usize> = (0..40)
        .filter(|&s| g.owner[s] == Some(owner) && crate::game::BOARD[s].kind == TileKind::Utility)
        .collect();
    let held: Vec<usize> = (0..2).filter(|&k| g.jail_holders[k] == Some(owner)).collect();
    for k in 0..4i64 {
        let x = ix + sgap + k * (cw + sgap);
        match k {
            0 | 1 => match utils.get(k as usize) {
                Some(&s) => cards.push(DeedRect { x, y: ry, w: cw, h: ch, space: s, ang: 0.0 }),
                None => slots.push((x, ry, cw, ch)),
            },
            _ => {
                if held.get((k - 2) as usize).is_some() {
                    jails.push((x, ry, cw, ch));
                } else {
                    slots.push((x, ry, cw, ch));
                }
            }
        }
    }
    DeedPanelLayout { owner, cards, slots, jails, y: y0, end_y: ry + ch + 6 }
}

/// Draw one owner's deeds panel from a precomputed layout (so the painted
/// cards and the mouse hit targets can never drift apart). Returns the y
/// right after the panel, for the caller's layout.
pub fn draw_deed_grid(fb: &mut [u32], w: usize, h: usize, g: &Game,
                      owner: usize, layout: &DeedPanelLayout) -> i64 {
    let (px, _py, pw, _ph) = panel_geom(w, h);
    let ix = px + 12;
    let iw = pw - 24;
    let mut y = layout.y;
    y += 2;
    fill_rect(fb, w, h, ix, y, iw, 2, rgb(70, 90, 130));
    y += 8;
    text_shadow(fb, w, h, ix, y, &format!("{}'S DEEDS:", g.players[owner].name), 1, rgb(150, 165, 195));
    for &(x, sy, sw, sh) in &layout.slots {
        slot_rect(fb, w, h, x, sy, sw, sh);
    }
    for r in &layout.cards {
        draw_panel_card(fb, w, h, r.x, r.y, r.w, r.h, r.space, g, r.ang, 0, 0);
    }
    for &(x, jy, jw, jh) in &layout.jails {
        jail_free_card(fb, w, h, x, jy, jw, jh, g.players[owner].color, g);
    }
    layout.end_y
}

/// The big readable title deed at an explicit rect: the recreated classic
/// card image (gen_deeds.py, in the current game language) is shown; a red
/// MORTGAGED stamp is added on top when the property is mortgaged. With
/// `hint` the MORTGAGE/UNMORTGAGE + CLOSE buttons are drawn below the
/// card - used for the left-side inspect popup opened by clicking a deed
/// in the panel (viewer's own turn). `ihit` drives the button hover tint.
pub fn draw_deed_popup_at(fb: &mut [u32], w: usize, h: usize, g: &Game,
                          space: usize, rect: (i64, i64, i64, i64), hint: bool, ihit: IHit) {
    let (x, y, cw, chh) = rect;
    // soft drop shadow: offset downwards so it never spills above the card,
    // square corners so no black pokes out beside the card's square corners
    for s in (1..=6).rev() {
        gloss_rect(fb, w, h, x - s, y - s + 6, cw + 2 * s, chh + 2 * s, 0,
            rgb(0, 0, 0), rgb(0, 0, 0), rgb(0, 0, 0));
    }
    if let Some(px) = crate::deeds::get(crate::deeds::lang_idx(&g.language), space as u16,
                                        cw as u16, chh as u16) {
        crate::deeds::blit(fb, w, h, x, y, &px, cw as u16, chh as u16, 0.0, 1.0);
    } else {
        // fallback: plain cream card with the space name (assets are embedded,
        // so this should never trigger)
        let t = &crate::game::BOARD[space];
        gloss_rect(fb, w, h, x, y, cw, chh, 8, rgb(243, 240, 230), rgb(226, 223, 212), rgb(28, 30, 38));
        text_center_shadow(fb, w, h, x + cw / 2, y + chh / 2, &t.name, 2, rgb(40, 42, 50));
    }
    if g.mortgaged[space] {
        // cream band behind the stamp so it reads over the card's fine print
        fill_rect(fb, w, h, x + cw / 2 - 105, y + chh - 52, 210, 28, rgb(243, 240, 230));
        text_center_shadow(fb, w, h, x + cw / 2, y + chh - 46, "MORTGAGED", 2, rgb(200, 60, 50));
    }
    if hint {
        // on-the-fly buttons below the card: mortgage/unmortgage + close.
        // `hint` is only set for the panel inspect popup on the viewer's
        // own turn, so the mortgage button acts on that deed directly.
        let (mx0, my0, mw0, mh0) = deed_inspect_mortgage_btn(x, y, cw, chh);
        let (cx0, cy0, cw0, ch0) = deed_inspect_close_btn(x, y, cw, chh);
        let (btop, bbot, bbrd, blabel) = if g.mortgaged[space] {
            // unmortgage: costs mortgage value + 10% interest
            let cost = (crate::game::BOARD[space].price / 2)
                + ((crate::game::BOARD[space].price / 2) / 10);
            // check the DEED OWNER's cash: during a debt phase the acting
            // debtor may not be the current player
            let holder = g.owner[space].unwrap_or(g.current);
            let afford = g.players[holder].cash >= cost;
            let tt = if afford { rgb(88, 150, 210) } else { rgb(70, 80, 95) };
            (tt, rgb(35, 70, 120), rgb(190, 220, 255),
             format!("UNMORTGAGE ({}{})", g.language.cur(), cost))
        } else {
            (rgb(70, 150, 95), rgb(25, 95, 55), rgb(190, 240, 205),
             format!("MORTGAGE (+{}{})", g.language.cur(), crate::game::BOARD[space].price / 2))
        };
        let (btop, bbot, bbrd) = if ihit == IHit::InspectMortgage {
            (mix(btop, rgb(255, 255, 255), 0.18), bbot, bbrd)
        } else { (btop, bbot, bbrd) };
        gloss_rect(fb, w, h, mx0, my0, mw0, mh0, 10, btop, bbot, bbrd);
        let (ctop, cbot, cbrd) = if ihit == IHit::InspectClose {
            (rgb(235, 110, 100), rgb(120, 30, 30), rgb(255, 190, 175))
        } else {
            (rgb(190, 75, 70), rgb(120, 30, 30), rgb(255, 190, 175))
        };
        gloss_rect(fb, w, h, cx0, cy0, cw0, ch0, 10, ctop, cbot, cbrd);
        text_center_shadow(fb, w, h, mx0 + mw0 / 2, my0 + (mh0 - 14) / 2, &blabel, 1, rgb(255, 255, 255));
        text_center_shadow(fb, w, h, cx0 + cw0 / 2, cy0 + (ch0 - 14) / 2, "CLOSE", 1, rgb(255, 255, 255));
    }
}

/// The big readable title deed, centre screen: shown for one second when the
/// current player lands on an unowned buyable space.
pub fn draw_deed_popup(fb: &mut [u32], w: usize, h: usize, g: &Game, space: usize) {
    draw_deed_popup_at(fb, w, h, g, space,
        ((w as i64 - 320) / 2, (h as i64 - 480) / 2, 320, 480), false, IHit::None);
}

/// One kept "Get Out of Jail Free" card: the recreated classic card image
/// (jail window + figure, current language) with a small bar in the holder's
/// colour on the left edge, so card and holder read at a glance.
fn jail_free_card(fb: &mut [u32], w: usize, h: usize, x: i64, y: i64, wd: i64, ht: i64,
                  holder: (u8, u8, u8), g: &Game) {
    let hc = rgb(holder.0, holder.1, holder.2);
    if let Some(px) = crate::deeds::get(crate::deeds::lang_idx(&g.language), 99,
                                        wd as u16, ht as u16) {
        crate::deeds::blit(fb, w, h, x, y, &px, wd as u16, ht as u16, 0.0, 1.0);
    } else {
        gloss_rect(fb, w, h, x, y, wd, ht, 3,
            rgb(238, 236, 228), rgb(214, 211, 200), rgb(22, 24, 32));
    }
    fill_rect(fb, w, h, x + 2, y + 2, 3, ht - 4, hc);
}

/// Empty deed slot: faint outline so every fixed spot keeps its place from
/// the first turn, before anything in it is bought.
fn slot_rect(fb: &mut [u32], w: usize, h: usize, x: i64, y: i64, wd: i64, ht: i64) {
    let e = rgb(48, 58, 84);
    fill_rect(fb, w, h, x, y, wd, ht, rgb(22, 28, 46));
    fill_rect(fb, w, h, x, y, wd, 1, e);
    fill_rect(fb, w, h, x, y + ht - 1, wd, 1, e);
    fill_rect(fb, w, h, x, y, 1, ht, e);
    fill_rect(fb, w, h, x + wd - 1, y, 1, ht, e);
}

// ================= property chips (small deed-card images) =================

/// Small upright title-deed card image for the build / mortgage / trade
/// menus: the recreated classic card (the colour band is the identity - at
/// this size the street name is intentionally not readable), with a 1px
/// owner-colour border and the usual house / hotel / mortgage marks on top.
fn deed_chip(fb: &mut [u32], w: usize, h: usize, x: i64, y: i64, wd: i64, ht: i64,
             space: usize, g: &Game, owner: (u8, u8, u8)) {
    deed_card_img(fb, w, h, x, y, wd, ht, space, g, 0.0);
    let ob = rgb(owner.0, owner.1, owner.2);
    fill_rect(fb, w, h, x, y, wd, 1, ob);
    fill_rect(fb, w, h, x, y + ht - 1, wd, 1, ob);
    fill_rect(fb, w, h, x, y, 1, ht, ob);
    fill_rect(fb, w, h, x + wd - 1, y, 1, ht, ob);
    deed_state_marks(fb, w, h, x, y, wd, ht, space, g);
}

// ================= in-game UI =================

pub fn draw_game_ui(fb: &mut [u32], w: usize, h: usize, g: &Game, prompt: &str,
                    my_turn: bool, ihit: IHit, t: f32, shout_bottom: bool, buy_gate: bool,
                    auc_my: bool, deed_owner: Option<usize>, debt_me: bool) {
    let cur = &g.players[g.current];
    // whose deeds the panel shows below their card (None = the current player;
    // clicking a player card in the panel sets it to that player)
    let grid_owner = deed_owner.unwrap_or(g.current).min(g.players.len() - 1);
    // in a network game the buy popup belongs to the player whose turn it
    // is - everyone else just watches the decision. `buy_gate` carries the
    // caller's timing gate (pawn landed + settle delay) so the card never
    // pops up while the token is still walking to the property.
    let buy_showing = buy_gate && g.phase == Phase::Buy && !cur.is_ai() && my_turn;

    // ---- prompt pill: top center over the board (was a left panel) ----
    if !prompt.is_empty() {
        let cx = (w as i64 - 340) / 2;
        let sc = 2u32;
        let tw = prompt.len() as i64 * 6 * sc as i64 - sc as i64;
        let pw = tw + 36;
        let pxp = cx - pw / 2;
        gloss_rect(fb, w, h, pxp, 14, pw, 34, 12,
            rgb(24, 32, 56), rgb(12, 16, 30), rgb(120, 145, 200));
        font::draw_text(fb, w, h, (pxp + 18) as u32, 24, prompt, sc, rgb(250, 225, 130));
    }

    // ---- right panel (glass card, full height): players + properties + log ----
    let px = (w - 340) as i64;
    let py = 10i64;
    let pw = 330i64;
    let ph = h as i64 - 20;
    for s in (0..6).rev() {
        gloss_rect(fb, w, h, px - s, py - s + 3, pw + 2 * s, ph + 2 * s, 16 + s,
            rgb(0, 0, 0), rgb(0, 0, 0), rgb(0, 0, 0));
    }
    gloss_rect(fb, w, h, px, py, pw, ph, 14, CARD_TOP, CARD_BOT, CARD_EDGE);
    fill_rect(fb, w, h, px + 14, py + 1, pw - 28, 1, rgb(150, 180, 230));
    gloss_rect(fb, w, h, px + 12, py + 8, pw - 24, 4, 2, rgb(230, 60, 55), rgb(150, 20, 25), rgb(0, 0, 0));
    brackets(fb, w, h, px, py, pw, ph);

    let ix = px + 12; // inner x
    let iw = pw - 24;

    // header + dice
    title_gradient(fb, w, h, px + pw / 2, py + 18, "MONOPOLY 3D", 2);
    let d = g.dice;
    let dbl = d[0] == d[1];
    let ds = format!("DICE: {} + {} = {}{}", d[0], d[1], d[0] + d[1], if dbl { "  DOUBLE!" } else { "" });
    text_center_shadow(fb, w, h, px + pw / 2, py + 40, &ds, 1,
        if dbl { rgb(250, 210, 90) } else { rgb(190, 200, 220) });
    // free-parking pot badge (house rule TaxPot): taxes/fines collect here
    if g.rules.free_parking == FreeParkingRule::TaxPot {
        let pot = format!("POT: ${}", g.pot);
        text_shadow(fb, w, h, px + pw - 10 - pot.len() as i64 * 6, py + 18, &pot, 1, rgb(250, 210, 90));
    }

    // ---- player cards (compact: name / cash / tags; owned properties get
    // their own stacked deed section below) ----
    let mut y = py + 56;
    for (i, p) in g.players.iter().enumerate() {
        let curp = i == g.current && g.phase != Phase::GameOver;
        let chh = 42;
        let (top, bot) = if curp { (rgb(52, 70, 112), rgb(26, 36, 62)) } else { (rgb(28, 38, 62), rgb(14, 19, 34)) };
        gloss_rect(fb, w, h, ix, y, iw, chh, 10, top, bot, if curp { GOLD } else { rgb(70, 90, 130) });

        // glossy color ball
        let c = p.color;
        let bs = 26;
        let bx = ix + 10;
        let by = y + 10;
        for py2 in 0..bs {
            let vy = py2 as f32 / (bs - 1) as f32;
            let sheen = if vy < 0.4 { 0.55 * (1.0 - vy / 0.4) } else { 0.0 };
            let base = mix(rgb(c.0, c.1, c.2), rgb(c.0 / 3, c.1 / 3, c.2 / 3), vy);
            let col = mix(base, rgb(255, 255, 255), sheen);
            let half = (bs / 2) as f32 * (1.0 - (vy * 2.0 - 1.0) * (vy * 2.0 - 1.0)).max(0.0).sqrt();
            let x0 = (bx as f32 + bs as f32 / 2.0 - half).round() as i64;
            let x1 = (bx as f32 + bs as f32 / 2.0 + half).round() as i64;
            for pxx in x0..x1 { fill_rect(fb, w, h, pxx, by + py2, 1, 1, col); }
        }

        if p.alive {
            let tag = match p.kind { Kind::Human => "", Kind::Ai => " AI" };
            text_shadow(fb, w, h, ix + 44, y + 6, &format!("{}{}", p.name, tag), 1, rgb(240, 242, 250));
            text_shadow(fb, w, h, ix + 44, y + 18, &format!("CASH: {}{}", g.language.cur(), p.cash), 1, rgb(140, 230, 150));
            // right-aligned status tags
            let mut rx = ix + iw - 8;
            if p.in_jail {
                let s = "JAIL";
                rx -= s.len() as i64 * 6;
                text_shadow(fb, w, h, rx, y + 6, s, 1, rgb(250, 150, 90));
            }
            if !p.in_jail {
                let s = if curp { "TURN" } else { "" };
                if !s.is_empty() {
                    rx -= s.len() as i64 * 6 + 4;
                    text_shadow(fb, w, h, rx, y + 6, s, 1, GOLD);
                }
            }
            if curp {
                // gold arrow at the right edge
                let ay = y + chh / 2;
                for k in 0..7 {
                    fill_rect(fb, w, h, ix + iw - 6 - k, ay + k - 3, 1, 7 - 2 * k, GOLD);
                }
            }
        } else {
            text_shadow(fb, w, h, ix + 44, y + 12, &format!("{} - BANKRUPT", p.name), 1, rgb(150, 100, 100));
        }
        y += chh + 6;
        // a player's deeds sit right below their card: the viewed player
        // (clicked in the panel) or, by default, the current player
        if i == grid_owner && g.phase != Phase::GameOver {
            let layout = deed_panel_layout(g, grid_owner, w, h);
            y = draw_deed_grid(fb, w, h, g, i, &layout);
        }
    }


    // ---- current space ----
    y += 2;
    fill_rect(fb, w, h, ix, y, iw, 2, rgb(70, 90, 130));
    y += 10;
    let space = cur.pos;
    let tile = &crate::game::BOARD[space];
    text_shadow(fb, w, h, ix, y, "CURRENT SPACE:", 1, rgb(150, 165, 195));
    y += 12;
    let name = tile.name;
    text_shadow(fb, w, h, ix, y, name, 2, rgb(240, 240, 250));
    y += 20;
    let mut info = String::new();
    if tile.price > 0 { info = format!("PRICE: {}{}", g.language.cur(), tile.price); }
    if let Some(gr) = tile.group { info = format!("{}  {}", gr.name(), info); }
    if !info.is_empty() {
        text_shadow(fb, w, h, ix, y, &info, 1, rgb(170, 180, 200));
        y += 12;
    }
    match g.owner[space] {
        Some(o) => {
            let rent = g.rent_of(space, 1);
            let houses = g.houses[space];
            let hs = if houses == 5 { "HOTEL".to_string() } else if houses > 0 { format!("{} HOUSES", houses) } else { String::new() };
            let mort_tag = if g.mortgaged[space] { "  [MORTGAGED]" } else { "" };
            let rent_txt = if g.mortgaged[space] { "NO RENT" } else { &format!("RENT: {}{}", g.language.cur(), rent) };
            text_shadow(fb, w, h, ix, y, &format!("OWNER: {}  {} {}{}", g.players[o].name, rent_txt, hs, mort_tag), 1, rgb(230, 200, 130));
        }
        None => {
            text_shadow(fb, w, h, ix, y, "OWNER: THE BANK", 1, rgb(150, 160, 180));
        }
    }

    // ---- log (moved here from the left side) ----
    y += 12;
    fill_rect(fb, w, h, ix, y, iw, 2, rgb(70, 90, 130));
    y += 8;
    text_shadow(fb, w, h, ix, y, "LOG:", 1, rgb(150, 165, 195));
    y += 12;
    // when the shoutbox sits at the bottom of this panel, the log stops
    // above it instead of hiding its newest lines behind the box
    // with the FOR SALE card docked at the panel bottom the log stops above
    // it (and above the shoutbox, which shifts up out of the card's way)
    let auc_up = g.phase == Phase::Auction;
    let card_up = (buy_showing && g.buy_space.is_some()) || auc_up;
    let log_bottom = if card_up {
        let cy = (h as i64) - 12 - ig::BUY_CARD_H;
        if shout_bottom { cy - 8 - 164 - 8 } else { cy - 8 }
    } else if shout_bottom { (h as i64) - 176 - 8 } else { py + ph - 12 };
    let avail = ((log_bottom - y) / 11).max(0);
    let n = g.log.len().min(avail as usize);
    let max_chars = (iw / 6) as usize;
    for (k, line) in g.log[g.log.len() - n..].iter().enumerate() {
        let shown: String = line.chars().take(max_chars).collect();
        let col = if line.starts_with("***") || line.starts_with("!!") {
            rgb(250, 120, 90)
        } else if k == n.saturating_sub(1) {
            rgb(235, 235, 245)
        } else {
            rgb(140, 152, 175)
        };
        text_shadow(fb, w, h, ix, y + k as i64 * 11, &shown, 1, col);
    }

    // ---- FOR SALE card: docked at the very bottom of the right panel ----
    if buy_showing && g.buy_space.is_some() {
        let rect = ig::buy_slot(w, h);
        draw_buy_popup(fb, w, h, g, g.buy_space.unwrap(), ihit, t, rect);
    }
    // ---- AUCTION card: same slot while an auction is running ----
    if auc_up {
        let rect = ig::buy_slot(w, h);
        draw_auction_panel(fb, w, h, g, auc_my, ihit, t, rect);
    }

    // ---- END TURN button: the move is resolved, trade/mortgage/build
    // time is up when this gets pressed. Stands out: big, gold, pulsing ----
    if g.phase == Phase::Roll && g.awaiting_end && !cur.is_ai() && my_turn {
        let (x, y, bw, bh) = ig::end_btn(w, h);
        let pulse = 0.5 + 0.5 * (t * 3.0).sin();
        let bg = mix(rgb(40, 70, 32), rgb(62, 108, 44), pulse);
        let border = if ihit == IHit::EndTurn { rgb(255, 235, 140) } else { rgb(214, 190, 84) };
        gloss_rect(fb, w, h, x, y, bw, bh, 12, bg, mix(bg, rgb(0, 0, 0), 0.35), border);
        let label = "END TURN  [E]";
        let tw = label.len() as i64 * 12;
        text_shadow(fb, w, h, x + (bw - tw) / 2, y + (bh - 16) / 2, label, 2, rgb(255, 246, 205));
    }

    // ---- DEBT banner: the player owes money and must raise it before
    // play continues (mortgage [M], trade [T], sell buildings) or declare
    // bankruptcy themselves. Shown to EVERYONE (it is public information),
    // but only the debtor's own seat gets the DECLARE BANKRUPTCY button.
    if g.phase == Phase::Debt {
        if let Some(d) = &g.debt {
            // `debt_me`: this client IS the debtor (net: own seat; local:
            // a human debtor at the keyboard) - only then does the banner
            // offer the DECLARE BANKRUPTCY button and the M/T hints
            let is_me = debt_me;
            let cx = (w as i64 - 340) / 2;
            let bw2 = 420;
            let bx = cx - bw2 / 2;
            let by = (h as i64) - 210;
            let pulse = 0.5 + 0.5 * (t * 2.6).sin();
            let top = mix(rgb(150, 34, 30), rgb(196, 52, 44), pulse * 0.5);
            gloss_rect(fb, w, h, bx, by, bw2, 52, 12, top, rgb(84, 16, 14), rgb(255, 150, 130));
            let owed = format!("{} OWES {}{}  ({})", g.players[d.p].name, g.language.cur(), d.amount, d.why);
            let tw = owed.len() as i64 * 6;
            text_shadow(fb, w, h, bx + (bw2 - tw) / 2, by + 8, &owed, 1, rgb(255, 235, 225));
            let hint = if is_me { "RAISE THE MONEY: [B] SELL  [M] MORTGAGE  [T] TRADE  -  OR DECLARE BANKRUPTCY" }
                       else { "RAISING THE MONEY - SELL / MORTGAGE / TRADE" };
            let tw2 = hint.len() as i64 * 6;
            text_shadow(fb, w, h, bx + (bw2 - tw2) / 2, by + 26, hint, 1, rgb(255, 200, 185));
            // short on cash? say how much could still be raised
            let raisable = g.raisable(d.p);
            if raisable < d.amount as i64 {
                let short = format!("CASH + MORTGAGE VALUE: {}{} - STILL SHORT", g.language.cur(), raisable.max(0));
                let tw3 = short.len() as i64 * 6;
                text_shadow(fb, w, h, bx + (bw2 - tw3) / 2, by + 40, &short, 1, rgb(255, 170, 140));
            }
            if is_me {
                let (x, y, bw3, bh3) = ig::debt_bk_btn(w, h);
                let hov = ihit == IHit::DebtBankrupt;
                let (top2, bot2, brd2) = if hov {
                    (rgb(235, 110, 100), rgb(120, 30, 30), rgb(255, 190, 175))
                } else {
                    (rgb(190, 75, 70), rgb(120, 30, 30), rgb(255, 190, 175))
                };
                gloss_rect(fb, w, h, x, y, bw3, bh3, 10, top2, bot2, brd2);
                let label = "DECLARE BANKRUPTCY  [K]";
                text_center_shadow(fb, w, h, x + bw3 / 2, y + (bh3 - 14) / 2, label, 2, rgb(255, 255, 255));
            }
        }
    }
}

/// One-line summary of the house rules, shown in the lobby.
pub fn rules_summary(r: &Rules) -> String {
    format!("RULES:  AUCTIONS {}  |  EXTRA $200 ON GO {}  |  HOUSING {}  |  FREE PARKING {}",
        if r.auctions { "ON" } else { "OFF" },
        if r.go_landing_bonus { "ON" } else { "OFF" },
        if r.unlimited_housing { "UNLIMITED" } else { "BANK LIMIT" },
        match r.free_parking {
            FreeParkingRule::Official => "NOTHING",
            FreeParkingRule::TaxPot => "TAX POT",
            FreeParkingRule::BankBonus => "BANK $200",
        })
}

/// Compact one-line rules summary for the game list rows (shorter than
/// rules_summary so a full summary fits inside a 640px row).
pub fn rules_compact(r: &Rules) -> String {
    format!("AUCTIONS {} | GO BONUS {} | HOUSING {} | FREE PARKING {}",
        if r.auctions { "ON" } else { "OFF" },
        if r.go_landing_bonus { "ON" } else { "OFF" },
        if r.unlimited_housing { "UNLIMITED" } else { "BANK LIMIT" },
        match r.free_parking {
            FreeParkingRule::Official => "NOTHING",
            FreeParkingRule::TaxPot => "TAX POT",
            FreeParkingRule::BankBonus => "BANK $200",
        })
}

/// Modal house-rules menu: three toggles + DONE. Drawn over whatever
/// opened it (the start menu in local play, the lobby panel in net play).
pub fn draw_rules_menu(fb: &mut [u32], w: usize, h: usize, rules: &Rules, ihit: IHit, t: f32) {
    dim_screen(fb, w, h, 3, rgb(6, 9, 18));
    let (x, y, rw, rh) = ig::rules_card(w, h);
    menu_card(fb, w, h, x, y, rw, rh, "HOUSE RULES", 2);
    let labels = [
        "AUCTIONS (OFFICIAL: DECLINED LOTS GO TO AUCTION)",
        "EXTRA $200 WHEN LANDING EXACTLY ON GO",
        "UNLIMITED HOUSING (BANK HAS 32 HOUSES / 12 HOTELS)",
        "UNEVEN BUILDING ALLOWED (SKIP EVEN-BUILD RULE)",
        "FREE PARKING LANDING (CLICK TO CYCLE)",
    ];
    let on = [rules.auctions, rules.go_landing_bonus, rules.unlimited_housing, rules.allow_uneven_build];
    for i in 0..ig::RULES_ROWS {
        let (rx, ry, rrw, rrh) = ig::rules_row(i, w, h);
        let hov = ihit == IHit::RulesRow(i);
        let act = if i == 4 { rules.free_parking != FreeParkingRule::Official } else { on[i] };
        let (mut top, bot) = if act {
            (rgb(48, 110, 62), rgb(24, 66, 38))
        } else {
            (rgb(46, 58, 88), rgb(22, 28, 46))
        };
        if hov {
            top = mix(top, rgb(255, 255, 255), 0.12);
        }
        let brd = if act { rgb(140, 230, 160) } else { rgb(70, 90, 130) };
        gloss_rect(fb, w, h, rx, ry, rrw, rrh, 10, top, bot, brd);
        text_shadow(fb, w, h, rx + 14, ry + 10, &labels[i], 1, rgb(235, 240, 250));
        let (chip, ccol) = if i == 4 {
            let name = match rules.free_parking {
                FreeParkingRule::Official => "OFFICIAL: NOTHING",
                FreeParkingRule::TaxPot => "TAX POT",
                FreeParkingRule::BankBonus => "BANK $200",
            };
            (name.to_string(), if act { rgb(150, 250, 170) } else { rgb(150, 160, 185) })
        } else if on[i] {
            ("ON ".to_string(), rgb(150, 250, 170))
        } else {
            ("OFF".to_string(), rgb(150, 160, 185))
        };
        if i == 4 {
            let nx = rx + rrw - 10 - chip.len() as i64 * 6;
            text_shadow(fb, w, h, nx, ry + (rrh - 14) / 2, &chip, 1, ccol);
        } else {
            text_shadow(fb, w, h, rx + rrw - 66, ry + (rrh - 14) / 2, &chip, 2, ccol);
        }
    }
    let (dx, dy, dw, dh) = ig::rules_done(w, h);
    let hov = ihit == IHit::RulesDone;
    let pulse = 0.5 + 0.5 * (t * 2.4).sin();
    let top = if hov { rgb(120, 230, 140) } else { mix(rgb(70, 190, 95), rgb(100, 220, 120), pulse * 0.5) };
    gloss_rect(fb, w, h, dx, dy, dw, dh, 10, top, rgb(20, 110, 55), rgb(200, 255, 210));
    text_center_shadow(fb, w, h, dx + dw / 2, dy + (dh - 14) / 2, "DONE", 2, rgb(255, 255, 255));
    text_center_shadow(fb, w, h, x + rw / 2, y + rh - 78,
        "RULES LOCK IN WHEN THE GAME STARTS", 1, rgb(130, 145, 175));
}

/// Auction card docked at the very bottom of the right panel (same slot as
/// the FOR SALE card): the lot, the highest bid, who is bidding and the
/// bid / pass-out buttons.
pub fn draw_auction_panel(fb: &mut [u32], w: usize, h: usize, g: &Game, my: bool,
                          ihit: IHit, t: f32, (x, y, rw, _rh): (i64, i64, i64, i64)) {
    let a = match &g.auction { Some(a) => a, None => return };
    let tile = &crate::game::BOARD[a.space];
    gloss_rect(fb, w, h, x, y, rw, ig::BUY_CARD_H, 12, rgb(52, 40, 24), rgb(26, 20, 12), rgb(240, 190, 110));
    text_shadow(fb, w, h, x + 14, y + 10, "AUCTION", 2, GOLD);
    text_shadow(fb, w, h, x + 14, y + 34, tile.name, 2, rgb(245, 235, 215));
    let bid = if a.high_bid > 0 {
        format!("HIGHEST BID: {}{}  ({})", g.language.cur(), a.high_bid,
            a.high_bidder.map(|b| g.players[b].name.clone()).unwrap_or_default())
    } else {
        "NO BIDS YET".to_string()
    };
    text_shadow(fb, w, h, x + 14, y + 58, &bid, 1, rgb(230, 200, 130));
    let turn_line = if my {
        "YOUR TURN - BID OR PASS OUT  [B]/[N]/[P]".to_string()
    } else {
        format!("BIDDING: {}", g.players[a.turn].name)
    };
    let pulse = 0.5 + 0.5 * (t * 3.0).sin();
    let col = if my { mix(rgb(150, 250, 170), rgb(255, 255, 255), pulse * 0.4) } else { rgb(150, 165, 195) };
    text_shadow(fb, w, h, x + 14, y + 74, &turn_line, 1, col);
    let out_line = if a.out.is_empty() {
        "NOBODY PASSED OUT YET".to_string()
    } else {
        format!("OUT: {}", a.out.iter().map(|&i| g.players[i].name.clone()).collect::<Vec<_>>().join(", "))
    };
    text_shadow(fb, w, h, x + 14, y + 90, &out_line, 1, rgb(190, 140, 130));
    let labels = ["BID +10", "BID +50", "PASS OUT"];
    for which in 0..3 {
        let (bx, by, bw, bh) = ig::auc_btn(which, (x, y, rw, ig::BUY_CARD_H));
        let hov = match which {
            0 => ihit == IHit::AucBid(10),
            1 => ihit == IHit::AucBid(50),
            _ => ihit == IHit::AucPass,
        };
        let (top, bot, brd, txt) = if !my {
            (rgb(40, 46, 62), rgb(24, 28, 40), rgb(70, 80, 100), rgb(120, 130, 150))
        } else if which == 2 {
            if hov {
                (rgb(200, 90, 80), rgb(120, 40, 34), rgb(250, 170, 160), rgb(255, 255, 255))
            } else {
                (rgb(150, 60, 52), rgb(90, 30, 26), rgb(220, 140, 130), rgb(240, 220, 215))
            }
        } else if hov {
            (rgb(120, 230, 140), rgb(35, 130, 70), rgb(200, 255, 210), rgb(255, 255, 255))
        } else {
            (rgb(60, 160, 90), rgb(28, 96, 50), rgb(150, 230, 175), rgb(240, 255, 245))
        };
        gloss_rect(fb, w, h, bx, by, bw, bh, 10, top, bot, brd);
        text_center_shadow(fb, w, h, bx + bw / 2, by + (bh - 14) / 2, labels[which], 2, txt);
    }
}

/// Buy/actions popup shown when a human lands on an unowned property.
pub fn draw_buy_popup(fb: &mut [u32], w: usize, h: usize, g: &Game, space: usize, ihit: IHit, t: f32,
                      (x, y, rw, rh): (i64, i64, i64, i64)) {
    let tile = &crate::game::BOARD[space];
    menu_card(fb, w, h, x, y, rw, rh, "FOR SALE", 3);

    // big group color swatch
    use crate::game::TileKind;
    let sw = match tile.kind {
        TileKind::Property => tile.group.map(|gr| gr.color()).unwrap_or((150, 150, 155)),
        TileKind::Railroad => (104, 110, 122),
        TileKind::Utility => (168, 178, 190),
        _ => (150, 150, 155),
    };
    gloss_rect(fb, w, h, x + 16, y + 48, 44, 30, 6,
        mix(rgb(sw.0, sw.1, sw.2), rgb(255, 255, 255), 0.30),
        mix(rgb(sw.0, sw.1, sw.2), rgb(0, 0, 0), 0.25), rgb(220, 228, 245));

    // name + price (narrow panel: truncate long names with an ellipsis)
    let maxn = ((rw - 80) / 12).max(4) as usize;
    let shown: String = if tile.name.chars().count() > maxn {
        let mut s: String = tile.name.chars().take(maxn - 1).collect();
        s.push('\u{2026}');
        s
    } else {
        tile.name.to_string()
    };
    text_shadow(fb, w, h, x + 70, y + 46, &shown, 2, rgb(245, 246, 252));
    let price_txt = format!("PRICE:  {}{}", g.language.cur(), tile.price);
    text_shadow(fb, w, h, x + 70, y + 64, &price_txt, 2, GOLD);

    // info lines
    let info = if let Some(gr) = tile.group { format!("{} GROUP", gr.name()) }
    else { match tile.kind { TileKind::Railroad => "RAILROAD", TileKind::Utility => "UTILITY", _ => "" }.to_string() };
    text_shadow(fb, w, h, x + 16, y + 86, &info, 1, rgb(170, 182, 205));
    if tile.kind == TileKind::Property || tile.kind == TileKind::Railroad || tile.kind == TileKind::Utility {
        let rent = g.rent_of(space, 1);
        let rent_txt = if tile.group.is_some() {
            let hc = if tile.house_cost > 0 { format!("   HOUSE/HOTEL COST: {}{}", g.language.cur(), tile.house_cost) } else { String::new() };
            format!("RENT: {}{}{}", g.language.cur(), rent, hc)
        } else {
            format!("RENT: {}{}", g.language.cur(), rent)
        };
        text_shadow(fb, w, h, x + 16, y + 98, &rent_txt, 1, rgb(170, 182, 205));
    }
    let cash = g.players[g.current].cash;
    let afford = cash >= tile.price;
    if !afford {
        // official rules: the buy decision stays open - the money can be
        // raised by mortgaging [M] or trading [T] while the popup is up,
        // and BUY lights up the moment the cash is there
        text_shadow(fb, w, h, x + 16, y + 110, &format!("NOT ENOUGH CASH ({}{}) - [M] MORTGAGE / [T] TRADE", g.language.cur(), cash), 1, rgb(250, 160, 110));
    }

    // BUY / PASS buttons
    let pulse = 0.5 + 0.5 * (t * 2.4).sin();
    for which in 0..2 {
        let (bx, by, bw, bh) = ig::buy_btn(which, (x, y, rw, rh));
        let hov = match which { 0 => ihit == IHit::Buy, _ => ihit == IHit::Pass };
        let (top, bot, brd, label) = if which == 0 {
            let tt = if afford { mix(rgb(70, 190, 95), rgb(110, 225, 130), pulse * 0.6) } else { rgb(70, 80, 95) };
            (if hov { mix(tt, rgb(255,255,255), 0.25) } else { tt }, rgb(20, 110, 55), rgb(200, 255, 210), "BUY  (B)")
        } else {
            (if hov { rgb(235, 110, 100) } else { rgb(190, 75, 70) }, rgb(120, 30, 30), rgb(255, 190, 175), "PASS  (P)")
        };
        let (top, bot, brd) = if which == 0 && !afford { (rgb(70, 80, 95), rgb(40, 46, 58), rgb(120, 130, 150)) } else { (top, bot, brd) };
        gloss_rect(fb, w, h, bx, by, bw, bh, 12, top, bot, brd);
        // scale 2: the panel-docked buttons are narrower than the old
        // top-band card's, so scale-3 labels would spill over the edge
        text_center_shadow(fb, w, h, bx + bw / 2, by + (bh - 14) / 2, label, 2, rgb(255, 255, 255));
    }
}

/// Compact glass OPTIONS pill, bottom-left corner (was: big left panels).
pub fn draw_options_pill(fb: &mut [u32], w: usize, h: usize, open: bool, ihit: IHit) {
    let (x, y, rw, rh) = ig::opt_pill(h);
    let hov = ihit == IHit::OptPill;
    let (top, bot) = if open {
        (rgb(88, 110, 158), rgb(38, 50, 80))
    } else if hov {
        (rgb(70, 90, 132), rgb(30, 40, 64))
    } else {
        (rgb(40, 52, 82), rgb(18, 24, 40))
    };
    gloss_rect(fb, w, h, x, y, rw, rh, 10, top, bot, if hov || open { rgb(160, 190, 240) } else { rgb(90, 120, 180) });
    text_center_shadow(fb, w, h, x + rw / 2, y + (rh - 14) / 2, "OPTIONS  [TAB]", 2, rgb(235, 240, 250));
}

pub struct OptState<'a> {
    pub lang: &'a str,
    pub spin: bool,
    pub net: &'a str,
}

/// The options menu itself - opens above the pill, bottom-left.
pub fn draw_options_menu(fb: &mut [u32], w: usize, h: usize, st: &OptState, ihit: IHit) {
    let (x, y, rw, rh) = ig::opt_card(h);
    menu_card(fb, w, h, x, y, rw, rh, "OPTIONS", 2);

    let items: [(&str, &str); ig::OPT_ITEMS] = [
        ("LANGUAGE", st.lang),
        ("CAMERA SPIN", if st.spin { "ON" } else { "OFF" }),
        ("NETWORK", st.net),
        ("TRADE MENU", "T"),
        ("MORTGAGE MENU", "M"),
        ("MAIN MENU", ""),
        ("QUIT GAME", "ESC"),
    ];
    for i in 0..ig::OPT_ITEMS {
        let (ix, iy, iw, ih) = ig::opt_item(i, h);
        let hov = ihit == IHit::Opt(i);
        let danger = i >= 5;
        let (top, bot, brd) = if hov {
            if danger { (rgb(150, 60, 55), rgb(80, 25, 25), rgb(230, 150, 140)) }
            else { (rgb(88, 110, 158), rgb(38, 50, 80), rgb(160, 190, 240)) }
        } else {
            (rgb(38, 50, 78), rgb(20, 26, 44), rgb(80, 100, 140))
        };
        gloss_rect(fb, w, h, ix, iy, iw, ih, 8, top, bot, brd);
        text_shadow(fb, w, h, ix + 12, iy + (ih - 14) / 2, items[i].0, 2, rgb(235, 240, 250));
        if !items[i].1.is_empty() {
            // value pill on the right
            let vw = items[i].1.len() as i64 * 6 + 14;
            let vx = ix + iw - vw - 8;
            gloss_rect(fb, w, h, vx, iy + (ih - 20) / 2, vw, 20, 6,
                rgb(60, 78, 116), rgb(30, 40, 64), rgb(120, 150, 200));
            text_center_shadow(fb, w, h, vx + vw / 2, iy + (ih - 7) / 2, items[i].1, 1, rgb(220, 228, 245));
        }
    }
}

/// Glossy mortgage menu (unified card), centered over the board.
/// Build / sell menu (key B): one row per owned property in a complete
/// colour group, with a build and a sell button each. Enabled states come
/// straight from the engine, so the picture never lies about what is legal.
pub fn draw_build_menu(fb: &mut [u32], w: usize, h: usize, g: &Game, actor: usize, ihit: IHit, scroll: usize) {
    let p = actor;
    let spaces = g.build_menu_spaces(p);
    // clamp in case the list shrank (property sold/mortgaged) since the
    // scroll offset was chosen
    let scroll = scroll.min(spaces.len().saturating_sub(ig::BLD_MAX_ROWS));
    let (x, y, rw, rh) = ig::bld_card(w, h, spaces.len());
    menu_card(fb, w, h, x, y, rw, rh, "BUILD / SELL", 2);
    text_center_shadow(fb, w, h, x + rw / 2, y + 38,
        &format!("{} - CASH: {}{}", g.players[p].name, g.language.cur(), g.players[p].cash),
        1, rgb(140, 230, 150));
    if spaces.is_empty() {
        text_center_shadow(fb, w, h, x + rw / 2, y + 70,
            "NO COMPLETE COLOUR GROUP YET", 2, rgb(160, 170, 195));
    }
    for (k, &s) in spaces.iter().enumerate().skip(scroll).take(ig::BLD_MAX_ROWS) {
        let (row, plus, sell) = ig::bld_rects(k - scroll, w, h, spaces.len());
        let t = &crate::game::BOARD[s];
        gloss_rect(fb, w, h, row.0, row.1, row.2, row.3, 5,
            rgb(30, 38, 60), rgb(22, 28, 46), rgb(80, 95, 130));
        deed_chip(fb, w, h, row.0 + 4, row.1 + 1, 18, 27, s, g, g.players[p].color);
        text_shadow(fb, w, h, row.0 + 28, row.1 + 8, t.name, 1, rgb(228, 234, 248));
        let state = match g.houses[s] {
            0 => "-".to_string(),
            5 => "HOTEL".to_string(),
            n => format!("{} HOUSE{}", n, if n > 1 { "S" } else { "" }),
        };
        let sw = state.len() as i64 * 6;
        text_shadow(fb, w, h, plus.0 - sw - 10, row.1 + 8, &state, 1, rgb(170, 182, 205));
        // build / sell buttons, greyed out when the engine says no
        let (cb, cs) = (g.can_build(p, s), g.can_sell(p, s));
        for (which, rect, en, label, top, bot, brd) in [
            (0, plus, cb,
             format!("+{}{}", g.language.cur(), t.house_cost),
             rgb(90, 200, 120), rgb(28, 110, 55), rgb(150, 240, 170)),
            (1, sell, cs,
             format!("-{}{}", g.language.cur(), t.house_cost / 2),
             rgb(220, 110, 90), rgb(150, 45, 35), rgb(250, 170, 150)),
        ] {
            let hov = (which == 0 && ihit == IHit::BldPlus(k))
                || (which == 1 && ihit == IHit::BldSell(k));
            let (top, bot, brd) = if !en {
                (rgb(58, 66, 84), rgb(34, 40, 54), rgb(90, 100, 120))
            } else if hov {
                (mix(top, rgb(255, 255, 255), 0.25), bot, mix(brd, rgb(255, 255, 255), 0.3))
            } else {
                (top, bot, brd)
            };
            gloss_rect(fb, w, h, rect.0, rect.1, rect.2, rect.3, 8, top, bot, brd);
            text_center_shadow(fb, w, h, rect.0 + rect.2 / 2, rect.1 + (rect.3 - 14) / 2,
                &label, 1, if en { rgb(255, 255, 255) } else { rgb(150, 158, 175) });
        }
    }
    if spaces.len() > ig::BLD_MAX_ROWS {
        // scroll row: which slice is showing + up/down buttons (the old
        // "... AND n MORE" text hid rows the player could never reach)
        let from = scroll + 1;
        let to = (scroll + ig::BLD_MAX_ROWS).min(spaces.len());
        text_shadow(fb, w, h, x + 16, y + 62 + ig::BLD_MAX_ROWS as i64 * 34 + 8,
            &format!("SHOWING {}-{} OF {}", from, to, spaces.len()), 1, rgb(140, 152, 175));
        for which in 0..2 {
            let en = if which == 0 { scroll > 0 } else { scroll + ig::BLD_MAX_ROWS < spaces.len() };
            let (bx, by, bw, bh) = ig::bld_scrollbtn(w, h, spaces.len(), which);
            let hov = (which == 0 && ihit == IHit::BldUp) || (which == 1 && ihit == IHit::BldDown);
            let (top, bot, brd, ac) = if !en {
                (rgb(40, 46, 62), rgb(30, 35, 48), rgb(70, 78, 96), rgb(105, 112, 130))
            } else if hov {
                (rgb(84, 104, 156), rgb(52, 68, 110), rgb(150, 175, 230), rgb(255, 255, 255))
            } else {
                (rgb(58, 70, 100), rgb(38, 48, 74), rgb(100, 120, 165), rgb(215, 224, 242))
            };
            gloss_rect(fb, w, h, bx, by, bw, bh, 6, top, bot, brd);
            // triangle arrow drawn from 1px rows (the bitmap font has no
            // triangle glyphs)
            let cx = bx + bw / 2;
            let cy = by + bh / 2 - 2;
            for i in 0..5i64 {
                let half = if which == 0 { i } else { 4 - i };
                fill_rect(fb, w, h, cx - half, cy - 4 + i, 2 * half + 1, 1, ac);
            }
        }
    }
    text_shadow(fb, w, h, x + 16, y + rh - 34, &g.bank_supply_line(), 1, rgb(150, 200, 235));
    let (cx, cy, cw, ch) = ig::bld_close(w, h, spaces.len());
    let hov = ihit == IHit::BldClose;
    let top = if hov { rgb(120, 230, 140) } else { rgb(70, 190, 95) };
    gloss_rect(fb, w, h, cx, cy, cw, ch, 8, top, rgb(20, 110, 55), rgb(200, 255, 210));
    text_center_shadow(fb, w, h, cx + cw / 2, cy + (ch - 14) / 2, "CLOSE", 1, rgb(255, 255, 255));
}

pub fn draw_mortgage_panel(fb: &mut [u32], w: usize, h: usize, g: &Game, actor: usize, sel_idx: usize, ihit: IHit) {
    let p = actor;
    let props = g.player_props(p);
    let (x, y, rw, rh) = ig::mort_card(w, h, props.len());
    menu_card(fb, w, h, x, y, rw, rh, "MORTGAGES", 2);

    // cash line under the title
    text_center_shadow(fb, w, h, x + rw / 2, y + 40,
        &format!("{} - CASH: {}{}", g.players[p].name, g.language.cur(), g.players[p].cash), 1, rgb(140, 230, 150));

    if props.is_empty() {
        text_center_shadow(fb, w, h, x + rw / 2, y + 70, "YOU OWN NO PROPERTIES", 2, rgb(160, 170, 195));
    }
    for (k, &s) in props.iter().enumerate().take(ig::MORT_MAX_ROWS) {
        let (rx, ry, rwd, _rhd) = ig::mort_row(k, w, h, props.len());
        let t = &crate::game::BOARD[s];
        let is_sel = k == sel_idx;
        let hov = ihit == IHit::MortRow(k);
        if is_sel || hov {
            let bg = if is_sel { rgb(52, 70, 112) } else { rgb(38, 50, 78) };
            gloss_rect(fb, w, h, rx, ry, rwd, 22, 5, bg, bg, if is_sel { GOLD } else { rgb(120, 150, 200) });
        }
        if is_sel {
            text_shadow(fb, w, h, rx + 4, ry + 7, ">", 1, GOLD);
        }
        deed_chip(fb, w, h, rx + 18, ry + 1, 14, 21, s, g, g.players[p].color);
        text_shadow(fb, w, h, rx + 40, ry + 7, t.name, 1, rgb(228, 234, 248));
        // right-aligned value
        let m = g.mortgaged[s];
        let mv = t.price as i64 / 2;
        let line = if m {
            format!("MORTGAGED - FREE FOR {}{}", g.language.cur(), mv * 11 / 10)
        } else {
            format!("VALUE {}{}", g.language.cur(), mv)
        };
        let lw = line.len() as i64 * 6;
        let col = if m { rgb(235, 160, 125) } else { rgb(170, 182, 205) };
        text_shadow(fb, w, h, rx + rwd - lw - 6, ry + 7, &line, 1, col);
    }
    if props.len() > ig::MORT_MAX_ROWS {
        text_shadow(fb, w, h, x + 18, y + 58 + ig::MORT_MAX_ROWS as i64 * 24,
            &format!("... AND {} MORE", props.len() - ig::MORT_MAX_ROWS), 1, rgb(140, 152, 175));
    }

    // MORTGAGE / UNMORTGAGE buttons
    let sel_ok = sel_idx < props.len();
    let can_mort = sel_ok && g.can_mortgage(p, props[sel_idx]);
    let can_unmort = sel_ok && g.can_unmortgage(p, props[sel_idx]);
    for which in 0..2 {
        let (bx, by, bw, bh) = ig::mort_btn(which, w, h, props.len());
        let (enabled, top, bot, brd, label) = if which == 0 {
            (can_mort, rgb(90, 200, 120), rgb(28, 110, 55), rgb(150, 240, 170), "MORTGAGE")
        } else {
            (can_unmort, rgb(90, 150, 255), rgb(30, 70, 190), rgb(160, 200, 255), "UNMORTGAGE")
        };
        let hov = match which { 0 => ihit == IHit::MortMort, _ => ihit == IHit::MortUnmort };
        let (top, bot, brd) = if !enabled {
            (rgb(58, 66, 84), rgb(34, 40, 54), rgb(90, 100, 120))
        } else if hov {
            (mix(top, rgb(255, 255, 255), 0.25), bot, mix(brd, rgb(255, 255, 255), 0.3))
        } else {
            (top, bot, brd)
        };
        gloss_rect(fb, w, h, bx, by, bw, bh, 10, top, bot, brd);
        text_center_shadow(fb, w, h, bx + bw / 2, by + (bh - 14) / 2, label, 2, if enabled { rgb(255, 255, 255) } else { rgb(150, 158, 175) });
    }
    text_center_shadow(fb, w, h, x + rw / 2, y + rh - 14,
        "CLICK ROW OR ARROWS - M CLOSES", 1, rgb(130, 145, 175));
}

/// Trade menu: two property columns (yours / partner's), cash controls for
/// both sides, partner picker, PROPOSE. In `await` mode the human partner
/// gets a summary + ACCEPT/REJECT instead.
pub struct TradeView<'a> {
    pub your_props: &'a [usize],
    pub their_props: &'a [usize],
    pub give: &'a [usize],
    pub get: &'a [usize],
    pub cash_out: u32,
    pub cash_in: u32,
    pub give_jail: u32,     // Get Out of Jail Free cards in the offer
    pub get_jail: u32,
    pub your_jail: u32,     // cards each side actually holds (stepper clamp)
    pub their_jail: u32,
    pub your_name: &'a str,
    pub their_name: &'a str,
    pub your_color: (u8, u8, u8),
    pub their_color: (u8, u8, u8),
    pub await_resp: bool,
    pub cur: &'a str, // currency symbol
    pub give_scroll: usize, // first visible row of the "you give" column
    pub get_scroll: usize,  // first visible row of the "you get" column
}

pub fn draw_trade_menu(fb: &mut [u32], w: usize, h: usize, g: &Game, tv: &TradeView, ihit: IHit, t: f32) {
    let rows = tv.your_props.len().max(tv.their_props.len());
    let (x, y, rw, rh) = ig::trade_card(w, h, rows);
    menu_card(fb, w, h, x, y, rw, rh, "TRADE", 3);

    if tv.await_resp {
        // ---- partner answer screen ----
        text_center_shadow(fb, w, h, x + rw / 2, y + 64,
            &format!("{} - DO YOU ACCEPT THIS TRADE?", tv.their_name), 2, rgb(245, 246, 252));
        let mut ly = y + 104;
        let mut line = |fb: &mut [u32], s: &str, col: u32| {
            text_center_shadow(fb, w, h, x + rw / 2, ly, s, 1, col);
            ly += 16;
        };
        let jail = |n: u32| -> String {
            if n == 0 { String::new() } else { format!(" + {} JAIL CARD{}", n, if n > 1 { "S" } else { "" }) }
        };
        line(fb, &format!("{} GIVES:  {} + {}{}{}", tv.your_name,
            prop_list(tv.your_name, tv.give), tv.cur, tv.cash_out, jail(tv.give_jail)), rgb(170, 220, 180));
        line(fb, &format!("{} GETS:   {} + {}{}{}", tv.their_name,
            prop_list(tv.their_name, tv.get), tv.cur, tv.cash_in, jail(tv.get_jail)), rgb(230, 180, 150));
        let pulse = 0.5 + 0.5 * (t * 2.4).sin();
        for which in 0..2 {
            let (bx, by, bw, bh) = ig::trade_btn(w, h, rows, which);
            let hov = match which { 0 => ihit == IHit::TradeAccept, _ => ihit == IHit::TradeReject };
            let (top, bot, brd, label) = if which == 0 {
                let tt = mix(rgb(70, 190, 95), rgb(110, 225, 130), pulse * 0.6);
                (if hov { mix(tt, rgb(255,255,255), 0.25) } else { tt }, rgb(20, 110, 55), rgb(200, 255, 210), "ACCEPT  (Y)")
            } else {
                (if hov { rgb(235, 110, 100) } else { rgb(190, 75, 70) }, rgb(120, 30, 30), rgb(255, 190, 175), "REJECT  (N)")
            };
            gloss_rect(fb, w, h, bx, by, bw, bh, 12, top, bot, brd);
            text_center_shadow(fb, w, h, bx + bw / 2, by + (bh - 21) / 2, label, 3, rgb(255, 255, 255));
        }
        return;
    }

    // ---- partner picker row ----
    let (lx, ly2, lw, lh) = ig::trade_tgt(w, h, rows, -1);
    let hov = ihit == IHit::TradeTgt(-1);
    gloss_rect(fb, w, h, lx, ly2, lw, lh, 6, if hov { rgb(88,110,158) } else { rgb(40,52,82) }, rgb(20,26,44), rgb(120,150,200));
    text_center_shadow(fb, w, h, lx + lw / 2, ly2 + 5, "<", 2, rgb(235,240,250));
    let (rx2, ry2, rw2, rh2) = ig::trade_tgt(w, h, rows, 1);
    let hov = ihit == IHit::TradeTgt(1);
    gloss_rect(fb, w, h, rx2, ry2, rw2, rh2, 6, if hov { rgb(88,110,158) } else { rgb(40,52,82) }, rgb(20,26,44), rgb(120,150,200));
    text_center_shadow(fb, w, h, rx2 + rw2 / 2, ry2 + 5, ">", 2, rgb(235,240,250));
    // partner name centered between the arrows, with color balls
    let sub = format!("{}  TRADES WITH  {}", tv.your_name, tv.their_name);
    text_center_shadow(fb, w, h, x + rw / 2, y + 54, &sub, 1, rgb(190, 200, 220));

    // ---- column headers ----
    text_shadow(fb, w, h, x + 24, y + 80, "YOU GIVE", 1, rgb(150, 200, 250));
    text_shadow(fb, w, h, x + 356, y + 80, "YOU GET", 1, rgb(250, 190, 150));

    // ---- property rows ----
    let draw_col = |fb: &mut [u32], col: usize, props: &[usize], sel: &[usize], owner_col: (u8,u8,u8), scroll: usize| {
        let vis = props.len().min(ig::TRADE_MAX_ROWS);
        // clamp the scroll so the window never runs past the end of the list
        let start = scroll.min(props.len().saturating_sub(vis));
        for i in 0..vis {
            let s = props[start + i];
            let (rx, ry, rwd, _rhd) = ig::trade_row(w, h, rows, col, i);
            let is_sel = sel.contains(&s);
            let hov = match (col, ihit) {
                (0, IHit::TradeChip(false, k)) | (1, IHit::TradeChip(true, k)) => k == i,
                _ => false,
            };
            let bg = if is_sel { rgb(56, 78, 120) } else if hov { rgb(40, 54, 86) } else { rgb(24, 32, 54) };
            let brd = if is_sel { GOLD } else { rgb(70, 90, 130) };
            gloss_rect(fb, w, h, rx, ry, rwd, 22, 5, bg, mix(bg, rgb(0,0,0), 0.25), brd);
            deed_chip(fb, w, h, rx + 6, ry + 1, 14, 21, s, g, owner_col);
            let nm: String = crate::game::BOARD[s].name.chars().take(26).collect();
            text_shadow(fb, w, h, rx + 28, ry + 7, &nm, 1, if is_sel { rgb(255, 240, 190) } else { rgb(220, 228, 245) });
            let pr = format!("{}{}", tv.cur, crate::game::BOARD[s].price);
            let pw = pr.len() as i64 * 6;
            text_shadow(fb, w, h, rx + rwd - pw - 8, ry + 7, &pr, 1, rgb(150, 200, 160));
        }
        if props.len() > ig::TRADE_MAX_ROWS {
            // scroll band: "SHOWING a-b OF n" + up/down arrows (same pattern
            // as the build menu; the old "... AND n MORE" text hid rows the
            // player could never reach)
            let from = start + 1;
            let to = (start + vis).min(props.len());
            text_shadow(fb, w, h, x + (if col == 0 { 24 } else { 356 }), y + 100 + ig::TRADE_MAX_ROWS as i64 * 26 + 6,
                &format!("SHOWING {}-{} OF {}", from, to, props.len()), 1, rgb(140, 152, 175));
            for which in 0..2 {
                let en = if which == 0 { start > 0 } else { start + ig::TRADE_MAX_ROWS < props.len() };
                let (bx, by, bw, bh) = ig::trade_scrollbtn(w, h, rows, col, which);
                let hov = ihit == IHit::TradeScroll(col, if which == 0 { -1 } else { 1 });
                let (top, bot, brd, ac) = if !en {
                    (rgb(40, 46, 62), rgb(30, 35, 48), rgb(70, 78, 96), rgb(105, 112, 130))
                } else if hov {
                    (rgb(84, 104, 156), rgb(52, 68, 110), rgb(150, 175, 230), rgb(255, 255, 255))
                } else {
                    (rgb(58, 70, 100), rgb(38, 48, 74), rgb(100, 120, 165), rgb(215, 224, 242))
                };
                gloss_rect(fb, w, h, bx, by, bw, bh, 6, top, bot, brd);
                // triangle arrow drawn from 1px rows (the bitmap font has no
                // triangle glyphs)
                let cx = bx + bw / 2;
                let cy2 = by + bh / 2 - 2;
                for i in 0..5i64 {
                    let half = if which == 0 { i } else { 4 - i };
                    fill_rect(fb, w, h, cx - half, cy2 - 4 + i, 2 * half + 1, 1, ac);
                }
            }
        }
    };
    draw_col(fb, 0, tv.your_props, tv.give, tv.your_color, tv.give_scroll);
    draw_col(fb, 1, tv.their_props, tv.get, tv.their_color, tv.get_scroll);

    // ---- cash controls ----
    let cy = y + 100 + rows.min(ig::TRADE_MAX_ROWS) as i64 * 26 + 10 + ig::trade_extra(rows);
    text_shadow(fb, w, h, x + 24, cy + 5, &format!("YOU ADD:  {}{}", tv.cur, tv.cash_out), 1, rgb(220, 228, 245));
    text_shadow(fb, w, h, x + 356, cy + 5, &format!("THEY ADD: {}{}", tv.cur, tv.cash_in), 1, rgb(220, 228, 245));
    for side in 0..2 {
        for plus in [false, true] {
            let (bx, by, bw, bh) = ig::trade_cash_btn(w, h, rows, side, plus);
            let hov = ihit == IHit::TradeCash(side, if plus { 1 } else { -1 });
            let label = if plus { "+" } else { "-" };
            gloss_rect(fb, w, h, bx, by, bw, bh, 6,
                if hov { rgb(88, 110, 158) } else { rgb(40, 52, 82) }, rgb(20, 26, 44), rgb(120, 150, 200));
            text_center_shadow(fb, w, h, bx + bw / 2, by + 5, label, 2, rgb(235, 240, 250));
        }
    }

    // ---- Get Out of Jail Free steppers (kept cards are tradeable) ----
    text_shadow(fb, w, h, x + 24, cy + 35,
        &format!("JAIL CARDS: {} / {} HELD", tv.give_jail, tv.your_jail), 1, rgb(220, 228, 245));
    text_shadow(fb, w, h, x + 356, cy + 35,
        &format!("JAIL CARDS: {} / {} HELD", tv.get_jail, tv.their_jail), 1, rgb(220, 228, 245));
    for side in 0..2 {
        for plus in [false, true] {
            let (bx, by, bw, bh) = ig::trade_jail_btn(w, h, rows, side, plus);
            let hov = ihit == IHit::TradeJail(side, if plus { 1 } else { -1 });
            let label = if plus { "+" } else { "-" };
            gloss_rect(fb, w, h, bx, by, bw, bh, 6,
                if hov { rgb(120, 96, 158) } else { rgb(52, 40, 74) }, rgb(26, 20, 40), rgb(150, 130, 200));
            text_center_shadow(fb, w, h, bx + bw / 2, by + 5, label, 2, rgb(240, 235, 250));
        }
    }

    // ---- offer summary (below the buttons, above the footer hint) ----
    let sum = format!("YOUR OFFER: {}{} + {} PROP(S)    THEIRS: {}{} + {} PROP(S)",
        tv.cur, tv.cash_out, tv.give.len(), tv.cur, tv.cash_in, tv.get.len());
    text_center_shadow(fb, w, h, x + rw / 2, cy + 120, &sum, 1, rgb(160, 175, 205));

    // ---- PROPOSE / CANCEL ----
    let pulse = 0.5 + 0.5 * (t * 2.4).sin();
    for which in 0..2 {
        let (bx, by, bw, bh) = ig::trade_btn(w, h, rows, which);
        let hov = match which { 0 => ihit == IHit::TradePropose, _ => ihit == IHit::TradeCancel };
        let (top, bot, brd, label) = if which == 0 {
            let tt = mix(rgb(70, 190, 95), rgb(110, 225, 130), pulse * 0.6);
            (if hov { mix(tt, rgb(255,255,255), 0.25) } else { tt }, rgb(20, 110, 55), rgb(200, 255, 210), "PROPOSE  (ENTER)")
        } else {
            (if hov { rgb(120, 135, 165) } else { rgb(70, 82, 108) }, rgb(34, 40, 58), rgb(140, 155, 185), "CANCEL  (T)")
        };
        gloss_rect(fb, w, h, bx, by, bw, bh, 12, top, bot, brd);
        text_center_shadow(fb, w, h, bx + bw / 2, by + (bh - 14) / 2, label, 2, rgb(255, 255, 255));
    }
    text_center_shadow(fb, w, h, x + rw / 2, y + rh - 14,
        "CLICK PROPERTIES TO SELECT - NO BUILDINGS ON TRADED PROPS", 1, rgb(130, 145, 175));
}

fn prop_list(who: &str, props: &[usize]) -> String {
    if props.is_empty() { return "NOTHING".to_string(); }
    let _ = who;
    props.iter().map(|&s| crate::game::BOARD[s].name).collect::<Vec<_>>().join(", ")
}

/// Draw floating player markers above the pawns, projected from 3D.
/// `moving` = Some((player, x, z, hop)) keeps the marker glued to a walking token.
pub fn draw_board_labels(fb: &mut [u32], w: usize, h: usize, g: &Game, cam: &crate::render::Camera,
                         moving: Option<(usize, f32, f32, f32)>) {
    for (pi, p) in g.players.iter().enumerate() {
        if !p.alive { continue; }
        let (cx, cz) = match moving {
            Some((mp, x, z, _)) if mp == pi => (x, z),
            _ => crate::scene::token_anchor(pi, p.pos),
        };
        if let Some((sx, sy, _)) = crate::render::project([cx, 0.85, cz], cam, w, h) {
            let label = format!("P{}", pi + 1);
            let tw = font::text_width(&label, 1) as f32;
            let x = (sx - tw * 0.5).round().max(0.0) as u32;
            let y = sy.round().max(0.0) as u32;
            let c = p.color;
            font::draw_text(fb, w, h, x + 1, y + 1, &label, 1, rgb(8, 8, 12));
            font::draw_text(fb, w, h, x, y, &label, 1, rgb(c.0, c.1, c.2));
        }
    }
}

pub fn draw_game_over(fb: &mut [u32], w: usize, h: usize, g: &Game, ihit: IHit) {
    dim_screen(fb, w, h, 2, rgb(4, 4, 8));
    let (x, y, rw, rh) = ig::go_card(w, h);
    menu_card(fb, w, h, x, y, rw, rh, "GAME OVER", 3);

    let cx = x + rw / 2;
    match g.winner {
        Some(win) => {
            let c = g.players[win].color;
            text_center_shadow(fb, w, h, cx, y + 66, &format!("{} WINS!", g.players[win].name), 4, rgb(c.0, c.1, c.2));
            text_center_shadow(fb, w, h, cx, y + 112,
                &format!("TURNS: {}   NET WORTH: {}{}", g.turn_no, g.language.cur(), g.net_worth(win)), 2, rgb(200, 210, 230));
        }
        None => {
            text_center_shadow(fb, w, h, cx, y + 66, "NO WINNER", 4, rgb(200, 200, 210));
            text_center_shadow(fb, w, h, cx, y + 112, &format!("TURNS: {}", g.turn_no), 2, rgb(200, 210, 230));
        }
    }

    for which in 0..2 {
        let (bx, by, bw, bh) = ig::go_btn(which, w, h);
        let hov = match which { 0 => ihit == IHit::GoNew, _ => ihit == IHit::GoMenu };
        let (top, bot, brd, label) = if which == 0 {
            (rgb(90, 200, 120), rgb(28, 110, 55), rgb(150, 240, 170), "NEW GAME  (N)")
        } else {
            (rgb(90, 150, 255), rgb(30, 70, 190), rgb(160, 200, 255), "MAIN MENU")
        };
        let (top, bot, brd) = if hov {
            (mix(top, rgb(255, 255, 255), 0.25), bot, mix(brd, rgb(255, 255, 255), 0.3))
        } else { (top, bot, brd) };
        gloss_rect(fb, w, h, bx, by, bw, bh, 12, top, bot, brd);
        text_center_shadow(fb, w, h, bx + bw / 2, by + (bh - 14) / 2, label, 2, rgb(255, 255, 255));
    }
    text_center_shadow(fb, w, h, cx, y + rh - 16, "ESC QUITS THE GAME", 1, rgb(130, 145, 175));
}

// ================= network: menu / lobby panel / join popup =================

fn nr(mx: i64, my: i64, x: i64, y: i64, rw: i64, rh: i64) -> bool {
    mx >= x && mx < x + rw && my >= y && my < y + rh
}

/// Everything the network menu draws; mirrors the client state in main.rs.
pub struct NetMenuView<'a> {
    pub addr: &'a str,
    pub port: &'a str,
    pub name: &'a str,
    pub game: &'a str,
    pub focus: Option<usize>,
    pub status: &'a str,
    pub status_err: bool,
    pub connecting: bool,
    pub connected: bool,
    pub games: &'a [GameInfo],
    /// House rules the host will use (the settings menu's RULES button
    /// edits exactly this; hosting sends it to the server).
    pub rules: Rules,
    /// Show the SERVER (host settings) button? Only for loopback
    /// connections - the server refuses the admin messages otherwise.
    pub show_server_btn: bool,
    pub hover: NetHit,
}

pub struct NetRects {
    pub card: (i64, i64, i64, i64),
    pub fields: [(i64, i64, i64, i64); 4],
    pub rows: [(i64, i64, i64, i64); 4],
    pub connect: (i64, i64, i64, i64),
    pub host: (i64, i64, i64, i64),
    pub join: (i64, i64, i64, i64),
    pub back: (i64, i64, i64, i64),
    pub rules: (i64, i64, i64, i64),
    /// Top-left: opens the PUBLIC SERVERS directory overlay.
    pub public: (i64, i64, i64, i64),
    /// Next to PUBLIC: opens the SERVER (host settings) overlay; only
    /// drawn for loopback connections.
    pub server: (i64, i64, i64, i64),
}

pub fn net_menu_rects(w: usize, h: usize) -> NetRects {
    let cw = 700;
    let ch = 560;
    let x = (w as i64 - cw) / 2;
    let y = (h as i64 - ch) / 2 - 10;
    let mut rows = [(0i64, 0i64, 0i64, 0i64); 4];
    for (i, row) in rows.iter_mut().enumerate() {
        // two-line rows (36px tall, 41px step): game name + join state on
        // the first line, the room's house rules on the second, so joiners
        // see the rules before they commit. Fits 4 rows above the summary.
        *row = (x + 30, y + 272 + i as i64 * 41, 640, 36);
    }
    NetRects {
        card: (x, y, cw, ch),
        fields: [
            (x + 30, y + 104, 640, 42),  // 0 server
            (x + 30, y + 184, 140, 42),  // 1 port
            (x + 190, y + 184, 250, 42), // 2 name
            (x + 460, y + 184, 210, 42), // 3 game name
        ],
        rows,
        connect: (x + 30, y + 462, 150, 50),
        host: (x + 192, y + 462, 220, 50),
        join: (x + 424, y + 462, 166, 50),
        back: (x + 602, y + 462, 68, 50),
        // top-right corner: the title is centred, so this stays clear of it
        rules: (x + cw - 170, y + 34, 140, 40),
        // top-left: PUBLIC (directory) and SERVER (host settings, loopback
        // only). Kept left of the centred title and above the subtitle.
        public: (x + 30, y + 30, 120, 36),
        server: (x + 160, y + 30, 120, 36),
    }
}

pub fn net_menu_hit(mx: i64, my: i64, w: usize, h: usize) -> NetHit {
    let r = net_menu_rects(w, h);
    for (i, (x, y, rw, rh)) in r.fields.iter().enumerate() {
        if nr(mx, my, *x, *y, *rw, *rh) { return NetHit::Field(i); }
    }
    for (i, (x, y, rw, rh)) in r.rows.iter().enumerate() {
        if nr(mx, my, *x, *y, *rw, *rh) { return NetHit::Game(i); }
    }
    let (x, y, rw, rh) = r.connect;
    if nr(mx, my, x, y, rw, rh) { return NetHit::Connect; }
    let (x, y, rw, rh) = r.host;
    if nr(mx, my, x, y, rw, rh) { return NetHit::Host; }
    let (x, y, rw, rh) = r.join;
    if nr(mx, my, x, y, rw, rh) { return NetHit::Join; }
    let (x, y, rw, rh) = r.back;
    if nr(mx, my, x, y, rw, rh) { return NetHit::Back; }
    let (x, y, rw, rh) = r.rules;
    if nr(mx, my, x, y, rw, rh) { return NetHit::Rules; }
    let (x, y, rw, rh) = r.public;
    if nr(mx, my, x, y, rw, rh) { return NetHit::Public; }
    let (x, y, rw, rh) = r.server;
    if nr(mx, my, x, y, rw, rh) { return NetHit::Server; }
    NetHit::None
}

fn draw_field(fb: &mut [u32], w: usize, h: usize, r: (i64, i64, i64, i64), label: &str,
              value: &str, placeholder: &str, focused: bool, hov: bool, t: f32) {
    let (x, y, rw, rh) = r;
    text_shadow(fb, w, h, x, y - 22, label, 1, rgb(150, 170, 205));
    let brd = if focused { GOLD } else if hov { rgb(130, 160, 210) } else { rgb(70, 90, 130) };
    gloss_rect(fb, w, h, x, y, rw, rh, 8, rgb(13, 18, 34), rgb(8, 12, 24), brd);
    let (txt, dim) = if value.is_empty() { (placeholder, true) } else { (value, false) };
    text_shadow(fb, w, h, x + 10, y + (rh - 14) / 2, txt, 2,
        if dim { rgb(88, 100, 126) } else { rgb(235, 240, 250) });
    if focused && (t as i64 * 2) % 2 == 0 {
        let cx = x + 10 + value.len() as i64 * 12;
        fill_rect(fb, w, h, cx, y + 9, 2, rh - 18, GOLD);
    }
}

fn btn(fb: &mut [u32], w: usize, h: usize, r: (i64, i64, i64, i64), label: &str,
       disabled: bool, green: bool, hov: bool, t: f32) {
    let (x, y, rw, rh) = r;
    let pulse = 0.5 + 0.5 * (t * 2.4).sin();
    let (top, bot, brd, txt) = if disabled {
        (rgb(52, 60, 80), rgb(36, 42, 60), rgb(80, 90, 112), rgb(130, 140, 160))
    } else if green {
        let tt = mix(rgb(70, 190, 95), rgb(110, 225, 130), pulse * 0.6);
        (if hov { mix(tt, rgb(255, 255, 255), 0.25) } else { tt }, rgb(20, 110, 55), rgb(200, 255, 210), rgb(255, 255, 255))
    } else if hov {
        (rgb(88, 110, 158), rgb(38, 50, 80), rgb(160, 190, 240), rgb(240, 244, 252))
    } else {
        (rgb(46, 58, 88), rgb(22, 28, 46), rgb(70, 90, 130), rgb(190, 200, 218))
    };
    gloss_rect(fb, w, h, x, y, rw, rh, 10, top, bot, brd);
    let sc = if label.len() > 12 { 1 } else { 2 };
    text_center_shadow(fb, w, h, x + rw / 2, y + (rh - 7 * sc as i64) / 2, label, sc, txt);
}

pub fn draw_net_menu(fb: &mut [u32], w: usize, h: usize, v: &NetMenuView, t: f32) {
    dim_screen(fb, w, h, 4, rgb(6, 9, 18));
    let r = net_menu_rects(w, h);
    menu_card(fb, w, h, r.card.0, r.card.1, r.card.2, r.card.3, "NETWORK", 3);
    text_center_shadow(fb, w, h, r.card.0 + r.card.2 / 2, r.card.1 + 70,
        "PLAY MONOPOLY OVER THE INTERNET", 1, rgb(150, 165, 200));
    let hovf = |i: usize| v.hover == NetHit::Field(i);
    draw_field(fb, w, h, r.fields[0], "SERVER  (IP OR URL)", v.addr, "e.g. 192.168.1.50  OR  play.example.com", v.focus == Some(0), hovf(0), t);
    draw_field(fb, w, h, r.fields[1], "PORT", v.port, "7777", v.focus == Some(1), hovf(1), t);
    draw_field(fb, w, h, r.fields[2], "YOUR NAME", v.name, "Player-name", v.focus == Some(2), hovf(2), t);
    draw_field(fb, w, h, r.fields[3], "GAME NAME", v.game, "My Game", v.focus == Some(3), hovf(3), t);
    text_shadow(fb, w, h, r.fields[1].0 + 2, r.fields[1].1 + r.fields[1].3 + 6,
        "PORT MUST MATCH THE SERVER (DEFAULT: 7777)", 1, rgb(110, 124, 150));

    // hosted games list - click a row to join that game
    let list_top = r.rows[0].1 - 22;
    text_shadow(fb, w, h, r.fields[0].0, list_top, "GAMES ON THIS SERVER", 1, rgb(150, 170, 205));
    for i in 0..4 {
        let (rx, ry, rw, rh) = r.rows[i];
        match v.games.get(i) {
            Some(g) => {
                let hov = v.hover == NetHit::Game(i) && !g.started;
                let (top, bot, brd) = if g.started {
                    (rgb(28, 32, 46), rgb(20, 24, 36), rgb(58, 66, 88))
                } else if hov {
                    (mix(rgb(46, 58, 88), rgb(255, 255, 255), 0.22), rgb(26, 34, 56), GOLD)
                } else {
                    (rgb(24, 32, 54), rgb(16, 22, 40), rgb(70, 90, 130))
                };
                gloss_rect(fb, w, h, rx, ry, rw, rh, 8, top, bot, brd);
                let ncol = if g.started { rgb(140, 148, 166) } else { rgb(235, 240, 250) };
                let nm: String = g.name.chars().take(16).collect();
                text_shadow(fb, w, h, rx + 12, ry + 3, &nm, 2, ncol);
                let host: String = g.host.as_deref().unwrap_or("?").chars().take(9).collect();
                let info = format!("{}/{}   HOST: {}", g.players, g.max_players, host.to_uppercase());
                text_shadow(fb, w, h, rx + rw - 330, ry + 7, &info, 1, rgb(150, 165, 195));
                let st = if g.started { "IN GAME" } else { "CLICK TO JOIN" };
                let stc = if g.started { rgb(130, 138, 158) } else if hov { GOLD } else { rgb(140, 220, 160) };
                text_shadow(fb, w, h, rx + rw - 130, ry + 7, st, 1, stc);
                // second line: the room's house rules, always visible so a
                // joiner knows what they're walking into before joining
                let rc = if g.started { rgb(110, 118, 136) } else { rgb(150, 175, 210) };
                text_shadow(fb, w, h, rx + 12, ry + 22, &rules_compact(&g.rules), 1, rc);
            }
            None => {}
        }
    }
    if v.games.is_empty() {
        let msg = if v.connected {
            "NO GAMES HOSTED YET - NAME ONE AND CLICK HOST GAME"
        } else {
            "CONNECT TO A SERVER TO SEE THE GAMES IT HOSTS"
        };
        text_center_shadow(fb, w, h, r.card.0 + r.card.2 / 2, r.rows[1].1 + 6, msg, 1, rgb(120, 134, 160));
    }

    // house-rules summary: what hosting will use right now (the RULES
    // button up top edits it; the server stores it per hosted game)
    text_center_shadow(fb, w, h, r.card.0 + r.card.2 / 2, r.card.1 + 442,
        &rules_summary(&v.rules), 1, rgb(150, 175, 210));
    btn(fb, w, h, r.rules, "RULES", false, false, v.hover == NetHit::Rules, t);
    // PUBLIC: the ping-verified public-server directory (relayed by this
    // server). SERVER: host-machine settings, loopback connections only.
    btn(fb, w, h, r.public, "PUBLIC", !v.connected, false, v.hover == NetHit::Public && v.connected, t);
    if v.show_server_btn {
        btn(fb, w, h, r.server, "SERVER", !v.connected, false, v.hover == NetHit::Server && v.connected, t);
    }

    let conn_dis = v.connecting;
    btn(fb, w, h, r.connect, "CONNECT", conn_dis, false, v.hover == NetHit::Connect, t);
    let disabled = v.connecting || !v.connected;
    btn(fb, w, h, r.host, "HOST GAME", disabled || v.game.trim().is_empty(), true, v.hover == NetHit::Host && !disabled, t);
    btn(fb, w, h, r.join, "JOIN GAME", disabled || v.game.trim().is_empty(), false, v.hover == NetHit::Join && !disabled, t);
    btn(fb, w, h, r.back, "BACK", false, false, v.hover == NetHit::Back, t);
    let scol = if v.status_err { rgb(250, 130, 120) } else { rgb(170, 220, 180) };
    text_center_shadow(fb, w, h, r.card.0 + r.card.2 / 2, r.card.1 + 528, v.status, 1, scol);
    text_center_shadow(fb, w, h, r.card.0 + r.card.2 / 2, r.card.1 + 550,
        "CLICK A FIELD, THEN TYPE - CTRL+V PASTES.   HOST: NAME YOUR GAME.   JOIN: CLICK IT IN THE LIST.",
        1, rgb(120, 134, 160));
}

/// Lobby/status panel view; mirrors the client state in main.rs.
pub struct NetPanelView<'a> {
    pub room: &'a str,
    pub seat: usize,
    pub host_seat: usize,
    pub host: bool,
    pub started: bool,
    pub max_players: usize,
    pub net_active: bool,
    pub status: &'a str,
    pub status_err: bool,
    pub lobby: &'a [Option<String>],
    /// Per-seat ready flags from the server (parallel to lobby seats).
    pub ready: &'a [bool],
    /// House rules in force for this room (server-authoritative).
    pub rules: Rules,
}

pub fn lobby_humans(lobby: &[Option<String>]) -> usize {
    lobby.iter().filter(|s| s.is_some()).count()
}

pub fn net_panel_card(w: usize, h: usize) -> (i64, i64, i64, i64) {
    let cw = 600;
    let ch = 530;
    ((w as i64 - cw) / 2, (h as i64 - ch) / 2 - 10, cw, ch)
}

/// The 2/3/4 player-count pills shown to the host before the game starts.
pub fn players_pill_rects(w: usize, h: usize) -> Vec<(usize, i64, i64, i64, i64)> {
    let (x, y, rw, _) = net_panel_card(w, h);
    (2..=4).map(|n| (n, x + rw / 2 - 150 + (n - 2) as i64 * 104, y + 316, 90, 36)).collect()
}

/// Button list shared by draw and hit test: (action, rect, enabled).
pub fn panel_btn_layout(host: bool, started: bool, net_active: bool,
                        w: usize, h: usize) -> Vec<(NetPanelAction, i64, i64, i64, i64, bool)> {
    let (x, y, rw, _) = net_panel_card(w, h);
    let mut v: Vec<(NetPanelAction, i64, i64, i64, i64, bool)> = Vec::new();
    if host && !started {
        for (n, px, py, pw, ph) in players_pill_rects(w, h) {
            v.push((NetPanelAction::Players(n), px, py, pw, ph, true));
        }
    }
    let (bx, by, bw, bh) = (x + rw / 2 - 150, y + 372, 300, 56);
    if !started {
        if host {
            // START waits until every player is ready; START WITH AI is the
            // separate, opt-in "play against the computer" button
            v.push((NetPanelAction::Start, x + rw / 2 - 215, by, 200, bh, true));
            v.push((NetPanelAction::StartNow, x + rw / 2 + 15, by, 200, bh, true));
        } else {
            // joiners signal ready / not ready; the host controls the start
            v.push((NetPanelAction::Ready(true), x + rw / 2 - 100, by, 200, bh, true));
        }
    } else if !net_active {
        v.push((NetPanelAction::Enter, bx, by, bw, bh, true));
    } else if host {
        v.push((NetPanelAction::Restart, bx, by, bw, bh, true));
    }
    if !started && host {
        // HOUSE RULES: between CLOSE and DISC on the bottom row.
        // Host-only: the server treats the room's rules as the host's
        // per-game setting (anti-cheat); joiners see them read-only.
        v.push((NetPanelAction::Rules, x + 215, y + 456, 170, 42, true));
    }
    v.push((NetPanelAction::Close, x + 40, y + 456, 170, 42, true));
    v.push((NetPanelAction::Disc, x + rw - 210, y + 456, 170, 42, true));
    v
}

pub fn net_panel_hit(mx: i64, my: i64, v: &NetPanelView, w: usize, h: usize) -> Option<NetPanelAction> {
    for (a, x, y, rw, rh, en) in panel_btn_layout(v.host, v.started, v.net_active, w, h) {
        if en && nr(mx, my, x, y, rw, rh) { return Some(a); }
    }
    None
}

pub fn draw_net_panel(fb: &mut [u32], w: usize, h: usize, v: &NetPanelView,
                      hov: Option<NetPanelAction>, t: f32) {
    dim_screen(fb, w, h, 3, rgb(6, 9, 18));
    let (x, y, rw, rh) = net_panel_card(w, h);
    menu_card(fb, w, h, x, y, rw, rh, &format!("GAME: {}", v.room), 2);
    let scol = if v.status_err { rgb(250, 130, 120) } else { rgb(170, 220, 180) };
    text_center_shadow(fb, w, h, x + rw / 2, y + 66, v.status, 1, scol);
    // house rules summary so everybody sees what the host picked
    // the rules summary sits in the free band between the START/READY
    // button and the CLOSE/DISCONNECT row (the host hint lives at y+82)
    text_center_shadow(fb, w, h, x + rw / 2, y + 436, &rules_summary(&v.rules), 1, rgb(150, 175, 210));
    if v.host && !v.started {
        text_center_shadow(fb, w, h, x + rw / 2, y + 82, "YOU ARE THE HOST - START BEGINS WHEN ALL PLAYERS ARE READY",
            1, GOLD);
    }

    // seats: only the rows of the current player count (a 2- or 3-player
    // room must not show a fourth empty slot that looks like a missing player)
    for i in 0..v.max_players.min(4) {
        let sy = y + 92 + i as i64 * 54;
        let (sx, sw, sh) = (x + 28, rw - 56, 46);
        let name = v.lobby.get(i).and_then(|s| s.as_ref());
        let bg = if i == v.seat { rgb(40, 56, 92) } else { rgb(24, 32, 54) };
        let brd = if i == v.seat { GOLD } else { rgb(70, 90, 130) };
        gloss_rect(fb, w, h, sx, sy, sw, sh, 8, bg, mix(bg, rgb(0, 0, 0), 0.3), brd);
        let c = PLAYER_COLORS[i];
        gloss_rect(fb, w, h, sx + 8, sy + 7, 32, 32, 8,
            rgb(c.0, c.1, c.2), mix(rgb(c.0, c.1, c.2), rgb(0, 0, 0), 0.45), rgb(255, 255, 255));
        match name {
            Some(nm) => {
                text_shadow(fb, w, h, sx + 52, sy + 9, nm, 2, rgb(235, 240, 250));
                let mut tx = sx + 52 + nm.len() as i64 * 12 + 12;
                if i == v.host_seat {
                    text_shadow(fb, w, h, tx, sy + 15, "HOST", 1, GOLD);
                    tx += 40;
                }
                if i == v.seat {
                    text_shadow(fb, w, h, tx, sy + 15, "(YOU)", 1, rgb(140, 240, 170));
                }
                // ready badge on the right edge of the seat row
                if !v.started {
                    let rd = v.ready.get(i).copied().unwrap_or(false);
                    let (lbl, col) = if rd { ("READY", rgb(140, 240, 170)) } else { ("WAITING", rgb(150, 160, 185)) };
                    text_shadow(fb, w, h, sx + sw - 74, sy + 16, lbl, 1, col);
                }
            }
            None => {
                text_shadow(fb, w, h, sx + 52, sy + 16, "EMPTY   -   WAITING FOR A PLAYER", 1, rgb(120, 132, 158));
            }
        }
    }

    // host: player-count selector
    let pulse = 0.5 + 0.5 * (t * 2.4).sin();
    if v.host && !v.started {
        text_shadow(fb, w, h, x + rw / 2 - 250, y + 327, "PLAYERS", 1, rgb(150, 170, 205));
        for (n, px, py, pw, ph) in players_pill_rects(w, h) {
            let sel = n == v.max_players;
            let hovb = hov == Some(NetPanelAction::Players(n));
            let (top, bot, brd, txt) = if sel {
                (mix(rgb(70, 190, 95), rgb(110, 225, 130), pulse * 0.6), rgb(20, 110, 55), rgb(200, 255, 210), rgb(255, 255, 255))
            } else if hovb {
                (rgb(88, 110, 158), rgb(38, 50, 80), rgb(160, 190, 240), rgb(240, 244, 252))
            } else {
                (rgb(46, 58, 88), rgb(22, 28, 46), rgb(70, 90, 130), rgb(190, 200, 218))
            };
            gloss_rect(fb, w, h, px, py, pw, ph, 8, top, bot, brd);
            let label = n.to_string();
            text_center_shadow(fb, w, h, px + pw / 2, py + (ph - 14) / 2, &label, 2, txt);
        }
    }

    // buttons
    for (a, bx, by, bw, bh, en) in panel_btn_layout(v.host, v.started, v.net_active, w, h) {
        let hovb = hov == Some(a) && en;
        let (top, bot, brd, label, txt) = match a {
            NetPanelAction::Players(_) => continue,
            NetPanelAction::Rules => {
                if hovb {
                    (rgb(88, 110, 158), rgb(38, 50, 80), rgb(160, 190, 240), "RULES", rgb(240, 244, 252))
                } else {
                    (rgb(46, 58, 88), rgb(22, 28, 46), rgb(70, 90, 130), "RULES", rgb(180, 190, 210))
                }
            }
            NetPanelAction::Start => {
                // once the host pressed START the button cancels the start
                let host_wants = v.ready.get(v.host_seat).copied().unwrap_or(false);
                let (top, bot, brd, lbl) = if host_wants {
                    (if hovb { rgb(240, 170, 90) } else { rgb(205, 130, 55) },
                     rgb(120, 66, 20), rgb(240, 190, 130), "CANCEL START")
                } else if hovb {
                    (rgb(120, 230, 140), rgb(35, 130, 70), rgb(200, 255, 210), "START GAME")
                } else {
                    (mix(rgb(70, 190, 95), rgb(110, 225, 130), pulse * 0.6), rgb(20, 110, 55), rgb(200, 255, 210), "START GAME")
                };
                (top, bot, brd, lbl, rgb(255, 255, 255))
            }
            NetPanelAction::StartNow => {
                if hovb {
                    (rgb(150, 165, 200), rgb(84, 98, 130), rgb(200, 212, 240), "START WITH AI", rgb(255, 255, 255))
                } else {
                    (rgb(110, 124, 158), rgb(58, 68, 94), rgb(160, 175, 205), "START WITH AI", rgb(240, 244, 252))
                }
            }
            NetPanelAction::Ready(true) => {
                // the button flips MY state: green while I still have to
                // become ready, grey once I am (click = stand down)
                let mine = v.ready.get(v.seat).copied().unwrap_or(false);
                let (top, bot, brd, lbl) = if !mine {
                    if hovb {
                        (rgb(120, 230, 140), rgb(35, 130, 70), rgb(200, 255, 210), "I AM READY")
                    } else {
                        (mix(rgb(70, 190, 95), rgb(110, 225, 130), pulse * 0.6), rgb(20, 110, 55), rgb(200, 255, 210), "I AM READY")
                    }
                } else if hovb {
                    (rgb(150, 160, 185), rgb(84, 92, 112), rgb(200, 208, 228), "NOT READY")
                } else {
                    (rgb(110, 120, 145), rgb(58, 64, 84), rgb(160, 170, 195), "NOT READY")
                };
                (top, bot, brd, lbl, rgb(255, 255, 255))
            }
            NetPanelAction::Ready(false) => continue,
            NetPanelAction::Enter => {
                if hovb {
                    (rgb(120, 230, 140), rgb(35, 130, 70), rgb(200, 255, 210), "ENTER GAME", rgb(255, 255, 255))
                } else {
                    (mix(rgb(70, 190, 95), rgb(110, 225, 130), pulse * 0.6), rgb(20, 110, 55), rgb(200, 255, 210), "ENTER GAME", rgb(255, 255, 255))
                }
            }
            NetPanelAction::Restart => {
                if hovb { (rgb(240, 160, 80), rgb(150, 80, 25), rgb(255, 210, 150), "BACK TO LOBBY", rgb(255, 255, 255)) }
                else { (rgb(200, 125, 50), rgb(120, 62, 18), rgb(235, 180, 120), "BACK TO LOBBY", rgb(255, 255, 255)) }
            }
            NetPanelAction::Close => {
                if hovb { (rgb(120, 135, 165), rgb(70, 82, 108), rgb(170, 185, 215), "CLOSE", rgb(255, 255, 255)) }
                else { (rgb(88, 100, 128), rgb(52, 60, 84), rgb(130, 145, 175), "CLOSE", rgb(235, 240, 250)) }
            }
            NetPanelAction::Disc => {
                if hovb { (rgb(235, 110, 100), rgb(140, 45, 40), rgb(255, 190, 175), "DISCONNECT", rgb(255, 255, 255)) }
                else { (rgb(190, 75, 70), rgb(120, 30, 30), rgb(235, 150, 140), "DISCONNECT", rgb(255, 255, 255)) }
            }
        };
        gloss_rect(fb, w, h, bx, by, bw, bh, 10, top, bot, brd);
        let sc = if label.len() > 13 { 1 } else { 2 };
        text_center_shadow(fb, w, h, bx + bw / 2, by + (bh - 7 * sc as i64) / 2, label, sc, txt);
    }
    text_center_shadow(fb, w, h, x + rw / 2, y + rh - 14,
        "START BEGINS WHEN ALL PLAYERS ARE READY  -  START WITH AI FILLS THE REST",
        1, rgb(120, 134, 160));
}

/// Shoutbox geometry: pinned to the BOTTOM of the right panel (the players /
/// properties / log card), aligned with its inner margin. The game log
/// shrinks to stay clear of it while it is visible.
pub fn shoutbox_rect(w: usize, h: usize, shift: i64) -> (i64, i64, i64, i64) {
    // right panel: x = w-340 .. w-10 (inner x = w-328, width 306);
    // panel bottom edge is h-10, so the box ends 2px above it.
    // `shift` lifts the box while the FOR SALE card docks at the bottom.
    (w as i64 - 328, h as i64 - 176 - shift, 306, 164)
}

pub fn in_shoutbox(mx: i64, my: i64, w: usize, h: usize, shift: i64) -> bool {
    let (x, y, bw, bh) = shoutbox_rect(w, h, shift);
    nr(mx, my, x, y, bw, bh)
}

/// Draw the shoutbox: last messages plus the input line. `focus` shows the
/// blinking cursor and the "> " prompt in green.
pub fn draw_shoutbox(fb: &mut [u32], w: usize, h: usize, msgs: &[(String, String)],
                     input: &str, focus: bool, t: f32, shift: i64) {
    let (x, y, bw, bh) = shoutbox_rect(w, h, shift);
    let pulse = 0.5 + 0.5 * (t * 2.0).sin();
    let bg = if focus { mix(rgb(12, 18, 34), rgb(16, 34, 26), pulse * 0.5) } else { rgb(10, 14, 26) };
    gloss_rect(fb, w, h, x, y, bw, bh, 10, bg, mix(bg, rgb(0, 0, 0), 0.35),
        if focus { rgb(120, 220, 150) } else { rgb(70, 90, 130) });
    text_shadow(fb, w, h, x + 10, y + 7, "SHOUTBOX", 1, GOLD);
    text_shadow(fb, w, h, x + bw - 64, y + 7, "C: HIDE", 1, rgb(120, 134, 160));
    // last seven messages, newest at the bottom
    let max_chars = ((bw - 20) / 6).max(8) as usize;
    let start = msgs.len().saturating_sub(7);
    for (i, (nm, msg)) in msgs[start..].iter().enumerate() {
        let mut line = format!("{}: {}", nm, msg);
        if line.chars().count() > max_chars {
            let cut: String = line.chars().take(max_chars - 1).collect();
            line = format!("{}...", cut);
        }
        let ly = y + 22 + i as i64 * 13;
        let colon = line.find(':').map_or(0, |p| p + 1);
        let (npart, mpart) = line.split_at(colon.min(line.chars().count()));
        text_shadow(fb, w, h, x + 10, ly, npart, 1, rgb(240, 205, 120));
        text_shadow(fb, w, h, x + 10 + npart.chars().count() as i64 * 6, ly, mpart, 1, rgb(225, 232, 245));
    }
    // input line
    let iy = y + bh - 20;
    let cursor = if focus && (t * 2.0).sin() > 0.0 { "_" } else { " " };
    let mut input = input.to_string();
    if input.chars().count() > max_chars.saturating_sub(2) {
        let keep: String = input.chars().rev().take(max_chars.saturating_sub(2)).collect();
        input = keep.chars().rev().collect();
    }
    text_shadow(fb, w, h, x + 10, iy, &format!("> {}{}", input, cursor), 1,
        if focus { rgb(160, 245, 185) } else { rgb(120, 134, 160) });
}

/// Small "network waiting" status strip drawn at the top of the screen while
/// a LOCAL game runs in the background of a connected lobby.
/// Rect of the green network-waiting strip. Shared by the drawing code and
/// the click test so the clickable area can never disagree with the pixels.
pub fn net_strip_rect(line: &str) -> (i64, i64, i64, i64) {
    let tw = line.len() as i64 * 6 + 40;
    // top-LEFT, just under the prompt pill row (which ends at y=48)
    (12, 54, tw, 26)
}

pub fn draw_net_strip(fb: &mut [u32], w: usize, h: usize, line: &str, t: f32) {
    let (x, y, tw, th) = net_strip_rect(line);
    let pulse = 0.5 + 0.5 * (t * 2.0).sin();
    let bg = mix(rgb(14, 20, 38), rgb(24, 58, 42), pulse * 0.5);
    gloss_rect(fb, w, h, x, y, tw, th, 8, bg, rgb(8, 12, 24), rgb(110, 190, 140));
    text_center_shadow(fb, w, h, x + tw / 2, y + 9, line, 1, rgb(200, 240, 210));
}

/// "players are ready" popup; shown over the menu or a local game.
pub struct NetPopupView<'a> {
    pub title: &'a str,
    pub line1: &'a str,
    pub line2: &'a str,
    /// optional third detail line (trade offers use it for the "wants"
    /// list under the "gives" list)
    pub line3: Option<String>,
    /// false = passive notice: no buttons, click / any key dismisses it.
    pub buttons: bool,
    pub btn0: &'a str,
    pub btn1: &'a str,
}

pub fn net_popup_card(w: usize, h: usize) -> (i64, i64, i64, i64) {
    let cw = 620;
    let ch = 250;
    ((w as i64 - cw) / 2, (h as i64 - ch) / 2 - 10, cw, ch)
}

pub fn popup_btn(which: usize, w: usize, h: usize) -> (i64, i64, i64, i64) {
    let (x, y, _, _) = net_popup_card(w, h);
    if which == 0 { (x + 46, y + 158, 300, 54) } else { (x + 372, y + 158, 200, 54) }
}

pub fn net_popup_hit(mx: i64, my: i64, w: usize, h: usize) -> Option<NetPopupAction> {
    let (x, y, rw, rh) = popup_btn(0, w, h);
    if nr(mx, my, x, y, rw, rh) { return Some(NetPopupAction::Join); }
    let (x, y, rw, rh) = popup_btn(1, w, h);
    if nr(mx, my, x, y, rw, rh) { return Some(NetPopupAction::Later); }
    None
}

pub fn draw_net_popup(fb: &mut [u32], w: usize, h: usize, v: &NetPopupView,
                      hov: Option<NetPopupAction>, t: f32) {
    dim_screen(fb, w, h, 5, rgb(4, 6, 14));
    let (x, y, rw, rh) = net_popup_card(w, h);
    menu_card(fb, w, h, x, y, rw, rh, v.title, 2);
    text_center_shadow(fb, w, h, x + rw / 2, y + 74, v.line1, 2, rgb(245, 246, 252));
    text_center_shadow(fb, w, h, x + rw / 2, y + 106, v.line2, 1, rgb(170, 200, 235));
    if let Some(l3) = &v.line3 {
        text_center_shadow(fb, w, h, x + rw / 2, y + 128, l3, 1, rgb(232, 186, 150));
    }
    let pulse = 0.5 + 0.5 * (t * 2.6).sin();
    if v.buttons {
        let (bx, by, bw, bh) = popup_btn(0, w, h);
        let jh = hov == Some(NetPopupAction::Join);
        let tt = mix(rgb(70, 190, 95), rgb(110, 225, 130), pulse * 0.6);
        gloss_rect(fb, w, h, bx, by, bw, bh, 12,
            if jh { mix(tt, rgb(255, 255, 255), 0.25) } else { tt }, rgb(20, 110, 55), rgb(200, 255, 210));
        let sc = if v.btn0.len() > 20 { 1 } else { 2 };
        text_center_shadow(fb, w, h, bx + bw / 2, by + (bh - 7 * sc as i64) / 2, v.btn0, sc, rgb(255, 255, 255));
        let (bx, by, bw, bh) = popup_btn(1, w, h);
        let lh = hov == Some(NetPopupAction::Later);
        gloss_rect(fb, w, h, bx, by, bw, bh, 12,
            if lh { rgb(120, 135, 165) } else { rgb(70, 82, 108) }, rgb(34, 40, 58), rgb(140, 155, 185));
        let sc = if v.btn1.len() > 20 { 1 } else { 2 };
        text_center_shadow(fb, w, h, bx + bw / 2, by + (bh - 7 * sc as i64) / 2, v.btn1, sc, rgb(235, 240, 250));
        text_center_shadow(fb, w, h, x + rw / 2, y + rh - 14,
            "Y / N ANSWER   -   CLICK ANYWHERE ELSE TO DISMISS", 1, rgb(130, 145, 175));
    } else {
        text_center_shadow(fb, w, h, x + rw / 2, y + rh - 30,
            "CLICK OR PRESS ANY KEY TO CONTINUE", 1, rgb(130, 145, 175));
    }
}

// ---------- PUBLIC SERVERS directory overlay ----------
//
// The ping-verified list of other Monopoly servers on the internet,
// relayed by the server we are connected to (browsers cannot fetch the
// directory API themselves - CORS). Untrusted input: rows are only ever
// DISPLAYED and connected to on an explicit click.

/// Hit results for the directory overlay.
#[derive(PartialEq)]
pub enum DirHit { None, Row(usize), Refresh, Close }

pub struct DirRects {
    pub card: (i64, i64, i64, i64),
    pub rows: [(i64, i64, i64, i64); 8],
    pub refresh: (i64, i64, i64, i64),
    pub close: (i64, i64, i64, i64),
}

pub fn dir_menu_rects(w: usize, h: usize) -> DirRects {
    let cw = 660;
    let ch = 460;
    let x = (w as i64 - cw) / 2;
    let y = (h as i64 - ch) / 2;
    let mut rows = [(0i64, 0i64, 0i64, 0i64); 8];
    for (i, row) in rows.iter_mut().enumerate() {
        *row = (x + 30, y + 92 + i as i64 * 36, 600, 32);
    }
    DirRects {
        card: (x, y, cw, ch),
        rows,
        refresh: (x + 30, y + 398, 160, 44),
        close: (x + 470, y + 398, 160, 44),
    }
}

pub fn dir_menu_hit(mx: i64, my: i64, w: usize, h: usize) -> DirHit {
    let r = dir_menu_rects(w, h);
    for (i, (x, y, rw, rh)) in r.rows.iter().enumerate() {
        if nr(mx, my, *x, *y, *rw, *rh) { return DirHit::Row(i); }
    }
    let (x, y, rw, rh) = r.refresh;
    if nr(mx, my, x, y, rw, rh) { return DirHit::Refresh; }
    let (x, y, rw, rh) = r.close;
    if nr(mx, my, x, y, rw, rh) { return DirHit::Close; }
    DirHit::None
}

pub fn draw_dir_menu(fb: &mut [u32], w: usize, h: usize, servers: &[DirServer], status: &str, hov: DirHit, t: f32) {
    dim_screen(fb, w, h, 4, rgb(6, 9, 18));
    let r = dir_menu_rects(w, h);
    menu_card(fb, w, h, r.card.0, r.card.1, r.card.2, r.card.3, "PUBLIC SERVERS", 3);
    // status line from the server: LIVE / cached copy / unreachable / ...
    let scol = if status.contains("LIVE") { rgb(150, 220, 170) } else { rgb(230, 190, 120) };
    text_center_shadow(fb, w, h, r.card.0 + r.card.2 / 2, r.card.1 + 66, status, 1, scol);
    if servers.is_empty() {
        text_center_shadow(fb, w, h, r.card.0 + r.card.2 / 2, r.card.1 + 180,
            "NO SERVERS LISTED YET", 2, rgb(150, 165, 200));
        text_center_shadow(fb, w, h, r.card.0 + r.card.2 / 2, r.card.1 + 222,
            "SERVERS JOIN THE SHARED LIST THEMSELVES - CHECK BACK LATER", 1, rgb(120, 134, 160));
        text_center_shadow(fb, w, h, r.card.0 + r.card.2 / 2, r.card.1 + 244,
            "YOUR OWN SERVER CAN DO THE SAME: RUN IT WITH --SETUP", 1, rgb(120, 134, 160));
    } else {
        for (i, d) in servers.iter().enumerate().take(8) {
            let (rx, ry, rw, rh) = r.rows[i];
            let is_hov = hov == DirHit::Row(i);
            let (top, bot, brd) = if is_hov {
                (mix(rgb(46, 58, 88), rgb(255, 255, 255), 0.22), rgb(26, 34, 56), GOLD)
            } else {
                (rgb(24, 32, 54), rgb(16, 22, 40), rgb(70, 90, 130))
            };
            gloss_rect(fb, w, h, rx, ry, rw, rh, 6, top, bot, brd);
            let addr: String = d.addr.chars().take(30).collect();
            text_shadow(fb, w, h, rx + 12, ry + (rh - 14) / 2, &addr, 2, rgb(235, 240, 250));
            let st = "CLICK TO CONNECT";
            let stc = if is_hov { GOLD } else { rgb(140, 220, 160) };
            text_shadow(fb, w, h, rx + rw - 12 - st.len() as i64 * 7, ry + (rh - 14) / 2, st, 1, stc);
        }
        if servers.len() > 8 {
            text_center_shadow(fb, w, h, r.card.0 + r.card.2 / 2, r.card.1 + 382,
                &format!("SHOWING 8 OF {} LIVE SERVERS", servers.len()), 1, rgb(150, 165, 195));
        }
    }
    btn(fb, w, h, r.refresh, "REFRESH", false, false, hov == DirHit::Refresh, t);
    btn(fb, w, h, r.close, "CLOSE", false, false, hov == DirHit::Close, t);
}

// ---------- SERVER (host settings) overlay, loopback only ----------
//
// The host-machine view of the public-directory settings: advertising
// on/off, the external address, the directory status and whether an edit
// key is configured. The server only ever answers these messages from
// localhost, and the button is only drawn for loopback connections.

/// Hit results for the server-settings overlay. The publish confirmation
/// is modal: while it is up, only ConfirmYes / ConfirmNo / None answer.
#[derive(PartialEq)]
pub enum SrvHit { None, Field(usize), Save, Detect, Toggle, ConfirmYes, ConfirmNo, Close }

/// Everything the SERVER overlay renders, pre-built by the app so the draw
/// function needs no borrow of the whole app state.
pub struct SrvView {
    pub has_info: bool,
    pub advertising: bool,
    pub external_ip: String,
    pub external_port: u16,
    pub lan_ip: String,
    pub status: String,
    pub has_key: bool,
    /// the editable field contents (client-side buffers)
    pub ip_field: String,
    pub port_field: String,
    pub focus: Option<usize>,
    /// server rejection / validation error, shown INSIDE the overlay
    pub err: String,
    /// green note line under the address fields (detection feedback)
    pub note: String,
    /// an external-IP detection is in flight (dims the DETECT button)
    pub detecting: bool,
    pub confirm: bool,
}

pub struct SrvRects {
    pub card: (i64, i64, i64, i64),
    pub ip_field: (i64, i64, i64, i64),
    pub detect: (i64, i64, i64, i64),
    pub port_field: (i64, i64, i64, i64),
    pub save: (i64, i64, i64, i64),
    pub toggle: (i64, i64, i64, i64),
    pub close: (i64, i64, i64, i64),
    pub confirm_card: (i64, i64, i64, i64),
    pub confirm_ok: (i64, i64, i64, i64),
    pub confirm_cancel: (i64, i64, i64, i64),
}

pub fn srv_menu_rects(w: usize, h: usize) -> SrvRects {
    let cw = 660;
    let ch = 600;
    let x = (w as i64 - cw) / 2;
    let y = (h as i64 - ch) / 2;
    let kw = 480;
    let kh = 260;
    let kx = (w as i64 - kw) / 2;
    let ky = (h as i64 - kh) / 2;
    SrvRects {
        card: (x, y, cw, ch),
        ip_field: (x + 40, y + 170, 240, 42),
        detect: (x + 290, y + 170, 100, 42),
        port_field: (x + 400, y + 170, 80, 42),
        save: (x + 490, y + 170, 130, 42),
        toggle: (x + 40, y + 520, 300, 48),
        close: (x + 380, y + 520, 240, 48),
        confirm_card: (kx, ky, kw, kh),
        confirm_ok: (kx + 40, ky + 190, 230, 48),
        confirm_cancel: (kx + 290, ky + 190, 150, 48),
    }
}

pub fn srv_menu_hit(mx: i64, my: i64, w: usize, h: usize, confirm: bool) -> SrvHit {
    let r = srv_menu_rects(w, h);
    if confirm {
        // the publish confirmation is modal: nothing behind it answers
        if nr(mx, my, r.confirm_ok.0, r.confirm_ok.1, r.confirm_ok.2, r.confirm_ok.3) { return SrvHit::ConfirmYes; }
        if nr(mx, my, r.confirm_cancel.0, r.confirm_cancel.1, r.confirm_cancel.2, r.confirm_cancel.3) { return SrvHit::ConfirmNo; }
        return SrvHit::None;
    }
    if nr(mx, my, r.ip_field.0, r.ip_field.1, r.ip_field.2, r.ip_field.3) { return SrvHit::Field(0); }
    if nr(mx, my, r.detect.0, r.detect.1, r.detect.2, r.detect.3) { return SrvHit::Detect; }
    if nr(mx, my, r.port_field.0, r.port_field.1, r.port_field.2, r.port_field.3) { return SrvHit::Field(1); }
    if nr(mx, my, r.save.0, r.save.1, r.save.2, r.save.3) { return SrvHit::Save; }
    if nr(mx, my, r.toggle.0, r.toggle.1, r.toggle.2, r.toggle.3) { return SrvHit::Toggle; }
    if nr(mx, my, r.close.0, r.close.1, r.close.2, r.close.3) { return SrvHit::Close; }
    SrvHit::None
}

pub fn draw_srv_menu(fb: &mut [u32], w: usize, h: usize, v: &SrvView, hov: SrvHit, t: f32) {
    dim_screen(fb, w, h, 4, rgb(6, 9, 18));
    let r = srv_menu_rects(w, h);
    menu_card(fb, w, h, r.card.0, r.card.1, r.card.2, r.card.3, "SERVER", 3);
    let cx = r.card.0 + r.card.2 / 2;
    text_center_shadow(fb, w, h, cx, r.card.1 + 64,
        "HOST-MACHINE SETTINGS - ONLY AVAILABLE VIA LOCALHOST", 1, rgb(150, 165, 200));
    if !v.has_info {
        text_center_shadow(fb, w, h, cx, r.card.1 + 180,
            "WAITING FOR SERVER INFO...", 2, rgb(150, 165, 200));
        if !v.err.is_empty() {
            let e: String = v.err.chars().take(64).collect();
            text_center_shadow(fb, w, h, cx, r.card.1 + 470, &e, 1, rgb(250, 140, 120));
        }
        btn(fb, w, h, r.toggle, "TURN ADVERTISING ON", true, false, false, t);
        btn(fb, w, h, r.close, "CLOSE", false, false, hov == SrvHit::Close, t);
        return;
    }
    let lx = r.card.0 + 40;
    let vx = r.card.0 + 260;
    // this machine's LAN address - the target of the port-forward hint
    let lan = if v.lan_ip.is_empty() || v.lan_ip == "unknown" {
        "YOUR PC'S LAN IP".to_string()
    } else {
        v.lan_ip.clone()
    };
    text_shadow(fb, w, h, lx, r.card.1 + 92, "THIS MACHINE ON YOUR NETWORK:", 1, rgb(150, 170, 205));
    text_shadow(fb, w, h, lx + 250, r.card.1 + 92, &lan, 1, rgb(235, 240, 250));
    // external address: editable fields + SAVE
    text_shadow(fb, w, h, lx, r.card.1 + 122,
        "EXTERNAL ADDRESS - WHAT PLAYERS ON THE INTERNET WILL SEE", 1, rgb(150, 170, 205));
    draw_field(fb, w, h, r.ip_field, "YOUR EXTERNAL (INTERNET) IP", &v.ip_field,
        "e.g. 84.22.12.7", v.focus == Some(0), hov == SrvHit::Field(0), t);
    draw_field(fb, w, h, r.port_field, "PORT", &v.port_field,
        "7777", v.focus == Some(1), hov == SrvHit::Field(1), t);
    btn(fb, w, h, r.save, "SAVE", false, false, hov == SrvHit::Save, t);
    // look the external IP up automatically instead of typing it by hand
    btn(fb, w, h, r.detect, "DETECT", v.detecting, false, hov == SrvHit::Detect, t);
    if !v.note.is_empty() {
        let note: String = v.note.chars().take(60).collect();
        text_shadow(fb, w, h, lx, r.card.1 + 222, &note, 1, rgb(140, 220, 160));
    }
    // the noob-host port-forwarding explainer, condensed
    let p = if v.external_port >= 1 { v.external_port } else { 7777 };
    let y0 = r.card.1 + 244;
    text_shadow(fb, w, h, lx, y0, "TO LET PLAYERS FROM THE INTERNET REACH THIS SERVER:", 1, rgb(190, 205, 230));
    let l1 = format!("1. IN YOUR ROUTER: FORWARD TCP PORT {} TO {}:{}", p, lan, p);
    text_shadow(fb, w, h, lx, y0 + 22, &l1, 1, rgb(150, 165, 195));
    text_shadow(fb, w, h, lx, y0 + 40,
        "   ('PORT FORWARDING' / 'VIRTUAL SERVER' / 'NAT' IN THE ROUTER'S",
        1, rgb(150, 165, 195));
    text_shadow(fb, w, h, lx, y0 + 56,
        "   MANUAL; GIVE THIS PC A FIXED LOCAL IP FIRST)", 1, rgb(150, 165, 195));
    text_shadow(fb, w, h, lx, y0 + 78,
        "2. HIT DETECT (OR TYPE THE IP), SAVE, THEN SWITCH ADVERTISING ON.", 1, rgb(150, 165, 195));
    // status rows
    let ly = r.card.1 + 352;
    text_shadow(fb, w, h, lx, ly, "ADVERTISING", 1, rgb(150, 170, 205));
    text_shadow(fb, w, h, vx, ly - 2, if v.advertising { "ON" } else { "OFF" }, 2,
        if v.advertising { rgb(140, 220, 160) } else { rgb(150, 158, 176) });
    text_shadow(fb, w, h, lx, ly + 34, "DIRECTORY", 1, rgb(150, 170, 205));
    let st: String = v.status.chars().take(44).collect();
    text_shadow(fb, w, h, vx, ly + 34, &st, 1, rgb(190, 205, 230));
    text_shadow(fb, w, h, lx, ly + 64, "EDIT KEY", 1, rgb(150, 170, 205));
    text_shadow(fb, w, h, vx, ly + 62, if v.has_key { "SET" } else { "MISSING" }, 2,
        if v.has_key { rgb(140, 220, 160) } else { rgb(250, 150, 130) });
    // warning: advertising without a key can never add us to the list
    if v.advertising && !v.has_key {
        text_center_shadow(fb, w, h, cx, r.card.1 + 446,
            "NO EDIT KEY: THIS SERVER CANNOT BE ADDED TO THE SHARED LIST", 1, rgb(250, 170, 120));
        text_center_shadow(fb, w, h, cx, r.card.1 + 462,
            "RUN THE SERVER WITH --SETUP TO STORE ONE - SEE THE README", 1, rgb(150, 165, 195));
    }
    // server rejection / validation error, inside the overlay where it
    // cannot be missed (the status line behind it is dimmed)
    if !v.err.is_empty() {
        let e: String = v.err.chars().take(66).collect();
        text_center_shadow(fb, w, h, cx, r.card.1 + 490, &e, 1, rgb(250, 140, 120));
    }
    btn(fb, w, h, r.toggle,
        if v.advertising { "TURN ADVERTISING OFF" } else { "TURN ADVERTISING ON" },
        false, v.advertising, hov == SrvHit::Toggle, t);
    btn(fb, w, h, r.close, "CLOSE", false, false, hov == SrvHit::Close, t);
    // the publish confirmation sits on top of everything
    if v.confirm {
        draw_srv_confirm(fb, w, h, v, hov, t);
    }
}

/// "Are you sure? Click OK to advertise your server to the world." - the
/// consent dialog shown before anything is published to the shared list.
fn draw_srv_confirm(fb: &mut [u32], w: usize, h: usize, v: &SrvView, hov: SrvHit, t: f32) {
    dim_screen(fb, w, h, 6, rgb(3, 5, 10));
    let r = srv_menu_rects(w, h);
    let c = r.confirm_card;
    menu_card(fb, w, h, c.0, c.1, c.2, c.3, "ARE YOU SURE?", 3);
    let cx = c.0 + c.2 / 2;
    text_center_shadow(fb, w, h, cx, c.1 + 84,
        "CLICK OK TO ADVERTISE YOUR SERVER TO THE WORLD.", 1, rgb(235, 240, 250));
    if !v.external_ip.is_empty() {
        let p = if v.external_port >= 1 { v.external_port } else { 7777 };
        let l = format!("YOUR EXTERNAL ADDRESS: {}:{}", v.external_ip, p);
        text_center_shadow(fb, w, h, cx, c.1 + 112, &l, 1, rgb(150, 170, 205));
        text_center_shadow(fb, w, h, cx, c.1 + 130,
            "WILL BE PUBLISHED IN THE SHARED SERVER LIST.", 1, rgb(150, 170, 205));
    } else {
        text_center_shadow(fb, w, h, cx, c.1 + 112,
            "NO EXTERNAL ADDRESS IS SET - NOTHING WILL BE", 1, rgb(150, 170, 205));
        text_center_shadow(fb, w, h, cx, c.1 + 130,
            "PUBLISHED UNTIL YOU SAVE ONE FIRST.", 1, rgb(150, 170, 205));
    }
    if !v.has_key {
        text_center_shadow(fb, w, h, cx, c.1 + 158,
            "WARNING: WITHOUT AN EDIT KEY YOU CANNOT BE ADDED", 1, rgb(250, 170, 120));
    }
    btn(fb, w, h, r.confirm_ok, "OK - ADVERTISE IT", false, true, hov == SrvHit::ConfirmYes, t);
    btn(fb, w, h, r.confirm_cancel, "CANCEL", false, false, hov == SrvHit::ConfirmNo, t);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(buy: bool, mort: bool) -> HitCtx {
        HitCtx {
            w: 960, h: 540,
            buy, buy_rect: ig::buy_slot(960, 540),
            end: false,
            mort, mort_rows: 8,
            bld: false, bld_rows: 0,
            opt_open: false, game_over: false,
            trade: false, trade_await: false, trade_rows: 0,
            net_popup: false, net_panel: false,
            np_host: false, np_started: false, np_active: false, np_humans: 0,
            rules_menu: false, auc: false,
            debt_banner: false, roll_pill: false, roll_text: String::new(),
            deed_rects: vec![], player_cards: vec![], inspect_rect: None,
            inspect_actions: false,
        }
    }

    /// regression: the buy popup hosts the mortgage menu (raise cash while
    /// the FOR SALE card is open) - the popup must not swallow the menu's
    /// clicks, and must stay modal when no menu is open
    #[test]
    fn buy_popup_hosts_mortgage_menu_clicks() {
        // no menu on top: clicks off BUY/PASS are swallowed (modal)
        assert_eq!(ig::hit(10, 10, &ctx(true, false)), IHit::None);
        // mortgage menu open on top of the buy popup: rows answer clicks
        let c = ctx(true, true);
        let (x, y, rw, rh) = ig::mort_row(2, 960, 540, 8);
        assert_eq!(ig::hit(x + rw / 2, y + rh / 2, &c), IHit::MortRow(2));
        // ... and so do the MORTGAGE / UNMORTGAGE buttons
        let (x, y, rw, rh) = ig::mort_btn(0, 960, 540, 8);
        assert_eq!(ig::hit(x + rw / 2, y + rh / 2, &c), IHit::MortMort);
        let (x, y, rw, rh) = ig::mort_btn(1, 960, 540, 8);
        assert_eq!(ig::hit(x + rw / 2, y + rh / 2, &c), IHit::MortUnmort);
        // clicks off the menu are still swallowed, never passed to the board
        assert_eq!(ig::hit(10, 530, &c), IHit::None);
    }

    /// regression: with the FOR SALE popup up and no menu open, the deeds
    /// panel stays clickable (short on cash -> inspect a deed -> mortgage
    /// on the fly), while board clicks remain swallowed
    #[test]
    fn buy_popup_keeps_deeds_panel_clickable() {
        let mut c = ctx(true, false);
        // a deed card in the panel answers clicks even with the popup up
        c.deed_rects = vec![(500, 100, 60, 90, 39)];
        assert_eq!(ig::hit(530, 145, &c), IHit::DeedCard(39));
        // a player card too
        c.player_cards = vec![(700, 40, 100, 50)];
        assert_eq!(ig::hit(750, 65, &c), IHit::PlayerCard(0));
        // and the inspect popup with its buttons
        c.inspect_rect = Some(deed_inspect_rect(c.w, c.h));
        c.inspect_actions = true;
        let (x, y, rw, rh) = c.inspect_rect.unwrap();
        let (mx0, my0, mw0, mh0) = deed_inspect_mortgage_btn(x, y, rw, rh);
        assert_eq!(ig::hit(mx0 + mw0 / 2, my0 + mh0 / 2, &c), IHit::InspectMortgage);
        let (cx0, cy0, cw0, ch0) = deed_inspect_close_btn(x, y, rw, rh);
        assert_eq!(ig::hit(cx0 + cw0 / 2, cy0 + ch0 / 2, &c), IHit::InspectClose);
        // board clicks (away from panel widgets) are still swallowed
        assert_eq!(ig::hit(10, 530, &c), IHit::None);
    }
}
