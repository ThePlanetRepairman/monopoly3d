// game.rs - all Monopoly rules, board data, and AI decisions.

use serde::{Serialize, Deserialize};

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Group { Brown, LightBlue, Pink, Orange, Red, Yellow, Green, DarkBlue }

impl Group {
    pub fn name(&self) -> &'static str {
        match self {
            Group::Brown => "BROWN",
            Group::LightBlue => "LIGHT BLUE",
            Group::Pink => "PINK",
            Group::Orange => "ORANGE",
            Group::Red => "RED",
            Group::Yellow => "YELLOW",
            Group::Green => "GREEN",
            Group::DarkBlue => "DARK BLUE",
        }
    }
    /// Exact colour of the printed band on the board texture (sampled from
    /// assets/board_*.raw), so UI chips/swatches match the board 1:1.
    pub fn color(&self) -> (u8, u8, u8) {
        match self {
            Group::Brown => (134, 76, 56),
            Group::LightBlue => (172, 220, 240),
            Group::Pink => (197, 56, 132),
            Group::Orange => (236, 139, 44),
            Group::Red => (219, 36, 40),
            Group::Yellow => (255, 240, 4),
            Group::Green => (19, 168, 87),
            Group::DarkBlue => (0, 102, 164),
        }
    }
    pub fn all() -> [Group; 8] {
        [Group::Brown, Group::LightBlue, Group::Pink, Group::Orange,
         Group::Red, Group::Yellow, Group::Green, Group::DarkBlue]
    }
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum TileKind { Go, Property, Railroad, Utility, Tax, Chance, Chest, Jail, FreeParking, GoToJail }

#[derive(Clone, Copy)]
pub struct Tile {
    pub name: &'static str,
    pub kind: TileKind,
    pub price: u32,
    pub group: Option<Group>,
    pub house_cost: u32,
    /// rents[0]=base, [1..4]=1..4 houses, [5]=hotel
    pub rents: [u32; 6],
}

const fn prop(name: &'static str, price: u32, g: Group, rents: [u32; 6]) -> Tile {
    let house_cost = match g {
        Group::Brown | Group::LightBlue => 50,
        Group::Pink | Group::Orange => 100,
        Group::Red | Group::Yellow => 150,
        Group::Green | Group::DarkBlue => 200,
    };
    Tile { name, kind: TileKind::Property, price, group: Some(g), house_cost, rents }
}

const RAIL_RENTS: [u32; 6] = [25, 50, 100, 200, 200, 200];

pub const BOARD: [Tile; 40] = [
    Tile { name: "GO", kind: TileKind::Go, price: 0, group: None, house_cost: 0, rents: [0; 6] },
    prop("MEDITERRANEAN AVE", 60, Group::Brown, [2, 10, 30, 90, 270, 400]),
    Tile { name: "COMMUNITY CHEST", kind: TileKind::Chest, price: 0, group: None, house_cost: 0, rents: [0; 6] },
    prop("BALTIC AVE", 60, Group::Brown, [4, 20, 60, 180, 320, 500]),
    Tile { name: "INCOME TAX", kind: TileKind::Tax, price: 200, group: None, house_cost: 0, rents: [0; 6] },
    Tile { name: "READING RAILROAD", kind: TileKind::Railroad, price: 200, group: None, house_cost: 0, rents: RAIL_RENTS },
    prop("ORIENTAL AVE", 100, Group::LightBlue, [6, 30, 90, 270, 400, 550]),
    Tile { name: "CHANCE", kind: TileKind::Chance, price: 0, group: None, house_cost: 0, rents: [0; 6] },
    prop("VERMONT AVE", 100, Group::LightBlue, [6, 30, 90, 270, 400, 550]),
    prop("CONNECTICUT AVE", 120, Group::LightBlue, [8, 40, 100, 300, 450, 600]),
    Tile { name: "JAIL / JUST VISITING", kind: TileKind::Jail, price: 0, group: None, house_cost: 0, rents: [0; 6] },
    prop("ST. CHARLES PLACE", 140, Group::Pink, [10, 50, 150, 450, 625, 750]),
    Tile { name: "ELECTRIC COMPANY", kind: TileKind::Utility, price: 150, group: None, house_cost: 0, rents: [0; 6] },
    prop("STATES AVE", 140, Group::Pink, [10, 50, 150, 450, 625, 750]),
    prop("VIRGINIA AVE", 160, Group::Pink, [12, 60, 180, 500, 700, 900]),
    Tile { name: "PENNSYLVANIA RAILROAD", kind: TileKind::Railroad, price: 200, group: None, house_cost: 0, rents: RAIL_RENTS },
    prop("ST. JAMES PLACE", 180, Group::Orange, [14, 70, 200, 550, 750, 950]),
    Tile { name: "COMMUNITY CHEST", kind: TileKind::Chest, price: 0, group: None, house_cost: 0, rents: [0; 6] },
    prop("TENNESSEE AVE", 180, Group::Orange, [14, 70, 200, 550, 750, 950]),
    prop("NEW YORK AVE", 200, Group::Orange, [16, 80, 220, 600, 800, 1000]),
    Tile { name: "FREE PARKING", kind: TileKind::FreeParking, price: 0, group: None, house_cost: 0, rents: [0; 6] },
    prop("KENTUCKY AVE", 220, Group::Red, [18, 90, 250, 700, 875, 1050]),
    Tile { name: "CHANCE", kind: TileKind::Chance, price: 0, group: None, house_cost: 0, rents: [0; 6] },
    prop("INDIANA AVE", 220, Group::Red, [18, 90, 250, 700, 875, 1050]),
    prop("ILLINOIS AVE", 240, Group::Red, [20, 100, 300, 750, 925, 1100]),
    Tile { name: "B. & O. RAILROAD", kind: TileKind::Railroad, price: 200, group: None, house_cost: 0, rents: RAIL_RENTS },
    prop("ATLANTIC AVE", 260, Group::Yellow, [22, 110, 330, 800, 975, 1150]),
    prop("VENTNOR AVE", 260, Group::Yellow, [22, 110, 330, 800, 975, 1150]),
    Tile { name: "WATER WORKS", kind: TileKind::Utility, price: 150, group: None, house_cost: 0, rents: [0; 6] },
    prop("MARVIN GARDENS", 280, Group::Yellow, [24, 120, 360, 850, 1025, 1200]),
    Tile { name: "GO TO JAIL", kind: TileKind::GoToJail, price: 0, group: None, house_cost: 0, rents: [0; 6] },
    prop("PACIFIC AVE", 300, Group::Green, [26, 130, 390, 900, 1100, 1275]),
    prop("NORTH CAROLINA AVE", 300, Group::Green, [26, 130, 390, 900, 1100, 1275]),
    Tile { name: "COMMUNITY CHEST", kind: TileKind::Chest, price: 0, group: None, house_cost: 0, rents: [0; 6] },
    prop("PENNSYLVANIA AVE", 320, Group::Green, [28, 150, 450, 1000, 1200, 1400]),
    Tile { name: "SHORT LINE", kind: TileKind::Railroad, price: 200, group: None, house_cost: 0, rents: RAIL_RENTS },
    Tile { name: "CHANCE", kind: TileKind::Chance, price: 0, group: None, house_cost: 0, rents: [0; 6] },
    prop("PARK PLACE", 350, Group::DarkBlue, [35, 175, 500, 1100, 1300, 1500]),
    Tile { name: "LUXURY TAX", kind: TileKind::Tax, price: 100, group: None, house_cost: 0, rents: [0; 6] },
    prop("BOARDWALK", 400, Group::DarkBlue, [50, 200, 600, 1400, 1700, 2000]),
];

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Kind { Human, Ai }

#[derive(Clone, Serialize, Deserialize)]
pub struct Player {
    pub name: String,
    pub kind: Kind,
    pub color: (u8, u8, u8),
    pub cash: u32,
    pub pos: usize,
    pub in_jail: bool,
    pub jail_turns: u32,
    pub alive: bool,
    pub bankrupt_turn: u32,
    /// dropped out of a network game mid-play (connection gone): out of play
    /// like a bankrupt player, but the lobby seat is freed and the bank
    /// repossesses everything they owned
    #[serde(default)]
    pub gone: bool,
}

impl Player {
    pub fn is_ai(&self) -> bool { self.kind == Kind::Ai }
}

// Deliberately NOT the red/blue/green/orange of the old set: those clashed
// with the property group colours (red, light blue, green, orange, dark blue
// groups). These four read as "pieces" on the board and as LED colours.
pub const PLAYER_COLORS: [(u8, u8, u8); 4] = [
    (58, 118, 255), // electric blue (white was rejected: reads as "bank")
    (162, 72, 226),  // violet
    (28, 182, 196),  // teal
    (255, 196, 40),  // gold
];

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum Phase { Roll, Buy, Auction, GameOver, Debt }

/// The unresolved payment that put a player into `Phase::Debt`: raise the
/// money (mortgage, trade, sell buildings) or declare bankruptcy yourself.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Debt {
    /// seat that owes the money
    pub p: usize,
    pub amount: u32,
    /// creditor seat; None = the bank (taxes, fees, cards)
    pub to: Option<usize>,
    /// why ("RENT ON BOARDWALK", "INCOME TAX", ...)
    pub why: String,
}

/// The auction currently running, if any (Phase::Auction).
#[derive(Clone, Serialize, Deserialize)]
pub struct Auction {
    pub space: usize,
    pub high_bid: u32,
    pub high_bidder: Option<usize>,
    /// seat whose turn to bid or pass out it is
    pub turn: usize,
    /// seats that passed out and may no longer act
    pub out: Vec<usize>,
}

// ---------- cards ----------

#[derive(Clone, Serialize, Deserialize)]
pub enum CardEffect {
    Collect(u32),
    Pay(u32),
    CollectEach(u32),      // collect from every player
    PayEach(u32),          // pay every player
    MoveTo(usize),
    GoBack(usize),
    NearestRailroad,
    NearestUtility,
    RepairsPerHouse(u32, u32), // (house, hotel)
    Jail,
    GetOutOfJail,
}

fn cards(list: &[(&str, CardEffect)]) -> Vec<(String, CardEffect)> {
    list.iter().map(|(t, e)| (t.to_string(), e.clone())).collect()
}

fn chance_deck() -> Vec<(String, CardEffect)> {
    cards(&[
        ("ADVANCE TO GO", CardEffect::MoveTo(0)),
        ("ADVANCE TO ILLINOIS AVE", CardEffect::MoveTo(24)),
        ("ADVANCE TO ST. CHARLES PLACE", CardEffect::MoveTo(11)),
        ("TAKE A TRIP TO READING RAILROAD", CardEffect::MoveTo(5)),
        ("ADVANCE TO NEAREST RAILROAD - PAY DOUBLE RENT", CardEffect::NearestRailroad),
        ("ADVANCE TO NEAREST UTILITY - PAY 10X DICE", CardEffect::NearestUtility),
        ("BANK PAYS YOU DIVIDEND OF $50", CardEffect::Collect(50)),
        ("GET OUT OF JAIL FREE", CardEffect::GetOutOfJail),
        ("GO BACK 3 SPACES", CardEffect::GoBack(3)),
        ("GO TO JAIL", CardEffect::Jail),
        ("MADE GENERAL REPAIRS: $25 PER HOUSE $100 PER HOTEL", CardEffect::RepairsPerHouse(25, 100)),
        ("PAY POOR TAX OF $15", CardEffect::Pay(15)),
        ("TAKE A WALK ON BOARDWALK", CardEffect::MoveTo(39)),
        ("CHAIRMAN OF THE BOARD: PAY EACH PLAYER $50", CardEffect::PayEach(50)),
        ("BUILDING LOAN MATURES: COLLECT $150", CardEffect::Collect(150)),
        ("BANK ERROR IN YOUR FAVOR: COLLECT $200", CardEffect::Collect(200)),
    ])
}

fn chest_deck() -> Vec<(String, CardEffect)> {
    cards(&[
        ("ADVANCE TO GO", CardEffect::MoveTo(0)),
        ("BANK ERROR IN YOUR FAVOR: COLLECT $200", CardEffect::Collect(200)),
        ("DOCTOR'S FEE: PAY $50", CardEffect::Pay(50)),
        ("FROM SALE OF STOCK: COLLECT $50", CardEffect::Collect(50)),
        ("GET OUT OF JAIL FREE", CardEffect::GetOutOfJail),
        ("GRAND OPERA NIGHT: COLLECT $50 FROM EVERY PLAYER", CardEffect::CollectEach(50)),
        ("INCOME TAX REFUND: COLLECT $20", CardEffect::Collect(20)),
        ("IT IS YOUR BIRTHDAY: COLLECT $10 FROM EVERY PLAYER", CardEffect::CollectEach(10)),
        ("LIFE INSURANCE MATURES: COLLECT $100", CardEffect::Collect(100)),
        ("HOSPITAL FEES: PAY $100", CardEffect::Pay(100)),
        ("SCHOOL FEES: PAY $50", CardEffect::Pay(50)),
        ("CONSULTANCY FEE: PAY $25", CardEffect::Pay(25)),
        ("STREET REPAIRS: $40 PER HOUSE $115 PER HOTEL", CardEffect::RepairsPerHouse(40, 115)),
        ("BEAUTY CONTEST: SECOND PRIZE $10", CardEffect::Collect(10)),
        ("YOU INHERIT $100", CardEffect::Collect(100)),
        ("PROFIT FROM SALE OF STOCK: COLLECT $75", CardEffect::Collect(75)),
    ])
}

// ---------- game ----------

#[derive(Clone, Serialize, Deserialize)]
pub struct Game {
    pub players: Vec<Player>,
    pub owner: Vec<Option<usize>>,   // per space
    pub houses: Vec<u8>,             // per space: 0..4 houses, 5 = hotel
    pub current: usize,
    pub dice: [u32; 2],
    pub last_roll_sum: u32,
    pub phase: Phase,
    pub doubles_count: u32,
    /// Free-parking pot (house rule TaxPot): taxes, fines and fees collect
    /// here instead of vanishing into the bank; landing on FREE PARKING
    /// takes the whole pot.
    pub pot: u32,
    pub log: Vec<String>,
    pub winner: Option<usize>,
    pub turn_no: u32,
    /// monotonic state counter, bumped by the server on every broadcast;
    /// lets clients dedupe stale states reliably (log is trimmed)
    #[serde(default)]
    pub seq: u64,
    pub chest_deck: Vec<(String, CardEffect)>,
    pub chance_deck: Vec<(String, CardEffect)>,
    pub chest_idx: usize,
    pub chance_idx: usize,
    pub buy_space: Option<usize>,
    /// Set after the current player's move is fully resolved (and any buy
    /// decision made): the turn does NOT pass automatically anymore. The
    /// player may still trade, mortgage or build and ends the turn
    /// explicitly with END TURN.
    pub awaiting_end: bool,
    pub mortgaged: Vec<bool>,  // per space: true if mortgaged
    /// Holder of each of the two "Get Out of Jail Free" cards (one per deck
    /// copy); None = still in the box. Kept until used or traded.
    #[serde(default)]
    pub jail_holders: [Option<usize>; 2],
    pub language: Language,
    /// House rules in force for this game (official defaults; the lobby /
    /// start menu can deviate). Server-authoritative in net games.
    #[serde(default)]
    pub rules: Rules,
    /// The auction currently running, if any (Phase::Auction).
    #[serde(default)]
    pub auction: Option<Auction>,
    /// The unresolved payment that opened Phase::Debt (None outside Debt).
    #[serde(default)]
    pub debt: Option<Debt>,
    /// When the $50 jail fine opens a debt, the move the fine unlocks is
    /// deferred here; settle_debt resumes it once the money is raised.
    #[serde(default)]
    pub jail_pending_move: Option<usize>,
    #[serde(skip, default = "seed_rng")]
    rng: Rng,
}

/// OS-entropy seed for a fresh game (server-side; never client-controlled).
fn seed_rng() -> Rng {
    // crate::seed_now(): SystemTime panics on wasm32-unknown-unknown, which
    // would trap the browser client the moment a local game starts
    let h = crate::seed_now();
    Rng(if h == 0 { 0x9E3779B97F4A7C15 } else { h })
}

#[derive(Clone)]
pub struct Rng(pub u64);
impl Rng {
    pub fn next(&mut self, n: u64) -> u64 {
        // xorshift64*
        let mut x = self.0;
        x ^= x >> 12; x ^= x << 25; x ^= x >> 27;
        self.0 = x;
        (x.wrapping_mul(0x2545F4914F6CDD1D) >> 33) % n
    }
}

impl Game {
    pub fn new(kinds: [Kind; 4], count: usize, seed: u64) -> Game {
        Game::new_lang(kinds, count, seed, Language::default())
    }

    pub fn new_lang(kinds: [Kind; 4], count: usize, seed: u64, lang: Language) -> Game {
        let mut players = Vec::new();
        for i in 0..count {
            players.push(Player {
                name: format!("PLAYER {}", i + 1),
                kind: kinds[i],
                color: PLAYER_COLORS[i],
                cash: 1500,
                pos: 0,
                in_jail: false,
                jail_turns: 0,
                alive: true,
                bankrupt_turn: 0,
                gone: false,
            });
        }
        let mut g = Game {
            players,
            owner: vec![None; 40],
            houses: vec![0; 40],
            current: 0,
            dice: [1, 1],
            last_roll_sum: 0,
            phase: Phase::Roll,
            doubles_count: 0,
            log: vec!["GAME START! GOOD LUCK.".to_string()],
            winner: None,
            turn_no: 0,
            seq: 0,
            chest_deck: chest_deck(),
            chance_deck: chance_deck(),
            chest_idx: 0,
            chance_idx: 0,
            buy_space: None,
            awaiting_end: false,
            mortgaged: vec![false; 40],
            language: lang,
            rules: Rules::default(),
            pot: 0,
            auction: None,
            debt: None,
            jail_pending_move: None,
            jail_holders: [None, None],
            rng: Rng(seed | 1),
        };
        g.toss_first_turn();
        g
    }

    /// Opening ritual (official rules): every player rolls one die and the
    /// highest roller takes the first turn; tied players toss again.
    /// Deterministic from the game seed - the server runs this for network
    /// games, the client for local games - and the result travels with the
    /// state, so everyone sees the same first player.
    pub fn toss_first_turn(&mut self) {
        if self.players.len() < 2 {
            return;
        }
        let mut tied: Vec<usize> = (0..self.players.len()).collect();
        for attempt in 0..12 {
            let mut rolls: Vec<(usize, u32)> = Vec::new();
            let mut best = 0u32;
            for &p in &tied {
                let r = 1 + self.rng.next(6) as u32;
                rolls.push((p, r));
                if r > best {
                    best = r;
                }
            }
            let names: Vec<String> =
                rolls.iter().map(|(p, r)| format!("{} {}", self.players[*p].name, r)).collect();
            let winners: Vec<usize> =
                rolls.iter().filter(|(_, r)| *r == best).map(|(p, _)| *p).collect();
            if winners.len() == 1 || attempt == 11 {
                // safety cap: after 12 tosses the first of the tied players wins
                self.log(format!("FIRST TOSS: {}", names.join(" - ")));
                let w = winners[0];
                self.current = w;
                self.log(format!("{} TAKES THE FIRST TURN!", self.players[w].name));
                return;
            }
            self.log(format!("FIRST TOSS: {} - TIE", names.join(" - ")));
            tied = winners;
        }
    }

    /// Re-run the opening toss after the seats were renamed (the network
    /// server renames players to their lobby names AFTER Game::new rolled
    /// the first toss with placeholders): drops the old toss lines and
    /// rolls again, so the log always shows the real names.
    pub fn retoss_opening(&mut self) {
        self.log.retain(|l| !(l.starts_with("FIRST TOSS:") || l.ends_with("TAKES THE FIRST TURN!")));
        self.toss_first_turn();
    }

    pub fn cur(&self) -> &Player { &self.players[self.current] }
    pub fn cur_mut(&mut self) -> &mut Player { &mut self.players[self.current] }
    pub fn log(&mut self, s: impl Into<String>) { self.log.push(s.into()); }

    pub fn player_props(&self, p: usize) -> Vec<usize> {
        (0..40).filter(|&i| self.owner[i] == Some(p)).collect()
    }

    pub fn group_complete(&self, p: usize, g: Group) -> bool {
        let mut any = false;
        for i in 0..40 {
            if BOARD[i].group == Some(g) {
                if self.owner[i] != Some(p) { return false; }
                any = true;
            }
        }
        any
    }

    /// Houses currently standing on the board (a hotel returns its four
    /// houses to the bank, so hotels do not count here).
    pub fn houses_built(&self) -> u32 {
        self.houses.iter().map(|&h| if h == 5 { 0 } else { h as u32 }).sum()
    }

    /// Hotels currently standing on the board.
    pub fn hotels_built(&self) -> u32 {
        self.houses.iter().filter(|&&h| h == 5).count() as u32
    }

    pub fn can_build(&self, p: usize, space: usize) -> bool {
        let t = &BOARD[space];
        if t.kind != TileKind::Property { return false; }
        if self.owner[space] != Some(p) { return false; }
        let g = t.group.unwrap();
        if !self.group_complete(p, g) { return false; }
        let h = self.houses[space];
        if h >= 5 { return false; }
        // official: no building while any street of the group is mortgaged
        for i in 0..40 {
            if BOARD[i].group == Some(g) && self.mortgaged[i] { return false; }
        }
        // official bank supply: 32 houses / 12 hotels, unless the house
        // rule "unlimited housing" is on
        if !self.rules.unlimited_housing {
            if h < 4 && self.houses_built() >= HOUSE_SUPPLY { return false; }
            if h == 4 && self.hotels_built() >= HOTEL_SUPPLY { return false; }
        }
        // official even-build rule: after the build, no lot in the group may
        // differ by more than one building from another (2-2-3 or 0-0-1 are
        // fine; 2-0-0, or a hotel beside empty lots, are not). The house
        // rule "uneven building" switches it off.
        if !self.rules.allow_uneven_build {
            let mut lo = 4u8;
            let mut hi = 0u8;
            for i in 0..40 {
                if BOARD[i].group == Some(g) {
                    let lvl = if i == space { h + 1 } else { self.houses[i] };
                    if lvl < lo { lo = lvl; }
                    if lvl > hi { hi = lvl; }
                }
            }
            if hi - lo > 1 { return false; }
        }
        true
    }

    pub fn buildable_groups(&self, p: usize) -> Vec<(Group, usize)> {
        let mut out = Vec::new();
        for &g in Group::all().iter() {
            for i in 0..40 {
                if BOARD[i].group == Some(g) && self.can_build(p, i) {
                    out.push((g, i));
                    break;
                }
            }
        }
        out
    }

    pub fn build_house(&mut self, p: usize, space: usize) -> bool {
        let cost = BOARD[space].house_cost;
        if !self.rules.unlimited_housing {
            let h = self.houses[space];
            if h < 4 && self.houses_built() >= HOUSE_SUPPLY {
                self.log("BANK HAS NO HOUSES LEFT TO SELL".to_string());
                return false;
            }
            if h == 4 && self.hotels_built() >= HOTEL_SUPPLY {
                self.log("BANK HAS NO HOTELS LEFT TO SELL".to_string());
                return false;
            }
        }
        if !self.can_build(p, space) || self.players[p].cash < cost { return false; }
        self.players[p].cash -= cost;
        self.houses[space] += 1;
        let h = self.houses[space];
        self.log(format!("{} BUILDS {} ON {} ({} HOUSE{})",
            self.players[p].name, if h == 5 { "HOTEL" } else { "A HOUSE" },
            BOARD[space].name, h.saturating_sub(1), if h > 2 { "S" } else { "" }));
        true
    }

    /// Spaces shown in the build / sell menu: owned properties that sit in
    /// a complete colour group (the menu only appears once you own one).
    pub fn build_menu_spaces(&self, p: usize) -> Vec<usize> {
        (0..40)
            .filter(|&i| {
                BOARD[i].kind == TileKind::Property
                    && BOARD[i].group.map(|gr| self.group_complete(p, gr)).unwrap_or(false)
            })
            .collect()
    }

    /// One-line bank supply summary for the build menu.
    pub fn bank_supply_line(&self) -> String {
        if self.rules.unlimited_housing {
            "BANK: UNLIMITED HOUSING".to_string()
        } else {
            format!("BANK: {} HOUSES / {} HOTELS LEFT",
                HOUSE_SUPPLY.saturating_sub(self.houses_built()),
                HOTEL_SUPPLY.saturating_sub(self.hotels_built()))
        }
    }

    /// Selling mirrors building: buildings go back at half price, but only
    /// evenly and in reverse order - a lot may be sold only while no group
    /// mate stands higher than it. A hotel counts as its own level and may
    /// always come down, returning its four houses from the bank.
    pub fn can_sell(&self, p: usize, space: usize) -> bool {
        let t = &BOARD[space];
        if t.kind != TileKind::Property { return false; }
        if self.owner[space] != Some(p) { return false; }
        let v = self.houses[space];
        if v == 0 { return false; }
        let g = t.group.unwrap();
        if !self.rules.allow_uneven_build {
            for i in 0..40 {
                if BOARD[i].group == Some(g) && i != space && self.houses[i] > v { return false; }
            }
        }
        true
    }

    /// Sell one building (house, or hotel -> four houses) back to the bank
    /// at half the purchase price. Server-side this is the anti-cheat gate:
    /// only validated transactions ever change the board.
    pub fn sell_house(&mut self, p: usize, space: usize) -> bool {
        if !self.can_sell(p, space) { return false; }
        let gain = BOARD[space].house_cost / 2;
        let v = self.houses[space];
        if v == 5 {
            // hotel comes down: its four houses return from the bank stock
            if !self.rules.unlimited_housing && self.houses_built() + 4 > HOUSE_SUPPLY {
                self.log("BANK HAS NO HOUSES LEFT TO RETURN".to_string());
                return false;
            }
            self.houses[space] = 4;
            self.players[p].cash += gain;
            self.log(format!("{} SELLS THE HOTEL ON {} FOR ${}", self.players[p].name, BOARD[space].name, gain));
        } else {
            self.houses[space] = v - 1;
            self.players[p].cash += gain;
            self.log(format!("{} SELLS A HOUSE ON {} FOR ${}", self.players[p].name, BOARD[space].name, gain));
        }
        // the sale may cover an open debt: settle it right away
        self.check_debt_settled();
        true
    }

    pub fn mortgage_property(&mut self, p: usize, space: usize) -> bool {
        if self.owner[space] != Some(p) { return false; }
        if self.mortgaged[space] { return false; }
        if self.houses[space] > 0 { return false; } // Can't mortgage with buildings
        
        let mortgage_value = BOARD[space].price / 2;
        self.players[p].cash += mortgage_value;
        self.mortgaged[space] = true;
        self.log(format!("{} MORTGAGES {} FOR ${}", 
            self.players[p].name, BOARD[space].name, mortgage_value));
        // the mortgage may cover an open debt: settle it right away
        self.check_debt_settled();
        true
    }

    pub fn unmortgage_property(&mut self, p: usize, space: usize) -> bool {
        if self.owner[space] != Some(p) { return false; }
        if !self.mortgaged[space] { return false; }
        
        let unmortgage_cost = (BOARD[space].price / 2) + ((BOARD[space].price / 2) / 10); // 10% interest
        if self.players[p].cash < unmortgage_cost { return false; }
        
        self.players[p].cash -= unmortgage_cost;
        self.mortgaged[space] = false;
        self.log(format!("{} UNMORTGAGES {} FOR ${}", 
            self.players[p].name, BOARD[space].name, unmortgage_cost));
        true
    }

    pub fn can_mortgage(&self, p: usize, space: usize) -> bool {
        self.owner[space] == Some(p) && !self.mortgaged[space] && self.houses[space] == 0
    }

    pub fn can_unmortgage(&self, p: usize, space: usize) -> bool {
        self.owner[space] == Some(p) && self.mortgaged[space]
    }

    // ================= trading =================
    //
    // An offer: `from` (the proposer, must be the current player) hands over
    // `give` properties + `cash_out`, and asks for `get` properties + `cash_in`
    // from `to`. Mortgaged properties trade as-is (the mortgage travels with
    // them); properties with buildings cannot be traded (classic rule: sell
    // buildings first).

    /// Returns Some(reason) when the offer breaks a rule, None when it is legal.
    pub fn trade_error(&self, from: usize, to: usize, give: &[usize], get: &[usize],
                       cash_out: u32, cash_in: u32,
                       give_jail: u32, get_jail: u32) -> Option<String> {
        if from == to { return Some("CANNOT TRADE WITH YOURSELF".into()); }
        if !self.players[from].alive || !self.players[to].alive {
            return Some("TRADE PARTNER IS BANKRUPT".into());
        }
        if self.players[from].cash < cash_out { return Some("NOT ENOUGH CASH TO OFFER".into()); }
        if self.players[to].cash < cash_in { return Some("PARTNER CANNOT PAY THAT CASH".into()); }
        if self.jail_cards(from) < give_jail { return Some("NOT ENOUGH JAIL CARDS TO OFFER".into()); }
        if self.jail_cards(to) < get_jail { return Some("PARTNER HAS NO JAIL CARD TO GIVE".into()); }
        for &s in give {
            if self.owner[s] != Some(from) { return Some(format!("{} IS NOT YOURS", BOARD[s].name)); }
            if self.houses[s] > 0 { return Some(format!("SELL BUILDINGS ON {} FIRST", BOARD[s].name)); }
        }
        for &s in get {
            if self.owner[s] != Some(to) { return Some(format!("{} IS NOT THEIRS", BOARD[s].name)); }
            if self.houses[s] > 0 { return Some(format!("PARTNER HAS BUILDINGS ON {}", BOARD[s].name)); }
        }
        None
    }

    /// Execute a legal trade; properties (with mortgage state) and cash change
    /// hands. Logs the result. Returns false (and logs why) when illegal.
    pub fn exec_trade(&mut self, from: usize, to: usize, give: &[usize], get: &[usize],
                      cash_out: u32, cash_in: u32,
                      give_jail: u32, get_jail: u32) -> bool {
        if let Some(err) = self.trade_error(from, to, give, get, cash_out, cash_in, give_jail, get_jail) {
            self.log(format!("TRADE REJECTED: {}", err));
            return false;
        }
        for &s in give { self.owner[s] = Some(to); }
        for &s in get { self.owner[s] = Some(from); }
        // kept Get Out of Jail Free cards change hands too
        for _ in 0..give_jail {
            if let Some(s) = self.jail_holders.iter().position(|h| *h == Some(from)) {
                self.jail_holders[s] = Some(to);
            }
        }
        for _ in 0..get_jail {
            if let Some(s) = self.jail_holders.iter().position(|h| *h == Some(to)) {
                self.jail_holders[s] = Some(from);
            }
        }
        self.players[from].cash -= cash_out;
        self.players[from].cash += cash_in;
        self.players[to].cash += cash_out;
        self.players[to].cash -= cash_in;
        let list = |v: &[usize]| -> String {
            if v.is_empty() { "NONE".to_string() }
            else { v.iter().map(|&s| BOARD[s].name).collect::<Vec<_>>().join(", ") }
        };
        let jail = |n: u32| -> String {
            if n == 0 { String::new() } else { format!(" + {} JAIL CARD{}", n, if n > 1 { "S" } else { "" }) }
        };
        self.log(format!("TRADE OK: {} GIVES [{}] + ${}{} FOR [{}] + ${}{}",
            self.players[from].name, list(give), cash_out, jail(give_jail),
            list(get), cash_in, jail(get_jail)));
        // the incoming cash may cover an open debt: settle it right away
        self.check_debt_settled();
        true
    }

    /// AI decision for an offer where the AI is `to`: it receives `give` +
    /// `cash_out` and hands over `get` + `cash_in`. Properties count at face
    /// value (half when mortgaged), +50% when the pick completes the AI's
    /// colour group, and double against when it would hand the proposer a
    /// complete group. The AI keeps a $100 cushion. Accepts when the deal is
    /// at least ~8% in its favour.
    pub fn ai_trade_accepts(&self, ai: usize, from: usize, give: &[usize], get: &[usize],
                            cash_out: u32, cash_in: u32,
                            give_jail: u32, get_jail: u32) -> bool {
        let group_val = |s: usize, holder: usize, mut v: i64| -> i64 {
            if self.mortgaged[s] { v /= 2; }
            if let Some(gr) = BOARD[s].group {
                let complete = (0..40).filter(|&m| BOARD[m].group == Some(gr))
                    .all(|m| m == s || self.owner[m] == Some(holder));
                if complete { v += v / 2; }
            }
            v
        };
        let mut incoming = cash_out as i64;
        for &s in give { incoming += group_val(s, ai, BOARD[s].price as i64); }
        // a kept Get Out of Jail Free card is worth about its jail fee
        incoming += give_jail as i64 * 50;
        // outgoing: same valuation, but a pick that would hand the proposer a
        // complete colour group counts double (never give monopolies cheap)
        let mut outgoing = cash_in as i64;
        for &s in get {
            let mut v = BOARD[s].price as i64;
            if self.mortgaged[s] { v /= 2; }
            if let Some(gr) = BOARD[s].group {
                let feeds = (0..40).filter(|&m| BOARD[m].group == Some(gr))
                    .all(|m| m == s || self.owner[m] == Some(from));
                if feeds { v *= 2; }
            }
            outgoing += v;
        }
        outgoing += get_jail as i64 * 50;
        if self.players[ai].cash < cash_in.saturating_add(100) { outgoing += 60; }
        incoming * 100 >= outgoing * 108
    }

    pub fn ai_build(&mut self) {
        let p = self.current;
        loop {
            let cash = self.players[p].cash;
            if cash < 250 { break; }
            // find cheapest buildable spot in a complete group
            let mut best: Option<(u32, usize)> = None;
            for i in 0..40 {
                if BOARD[i].kind == TileKind::Property && self.can_build(p, i) {
                    if BOARD[i].house_cost <= cash && best.map(|b| BOARD[i].house_cost < b.0).unwrap_or(true) {
                        best = Some((BOARD[i].house_cost, i));
                    }
                }
            }
            match best {
                Some((_, i)) => { if !self.build_house(p, i) { break; } }
                None => break,
            }
        }
    }

    pub fn rent_of(&self, space: usize, multiplier: u32) -> u32 {
        // Mortgaged properties collect no rent
        if self.mortgaged[space] { return 0; }
        let t = &BOARD[space];
        let owner = match self.owner[space] { Some(o) => o, None => return 0 };
        match t.kind {
            TileKind::Railroad => {
                let n = self.player_props(owner).iter().filter(|&&i| BOARD[i].kind == TileKind::Railroad).count() as u32;
                let base = [0, 25, 50, 100, 200][n as usize];
                base * multiplier.max(1)
            }
            TileKind::Utility => {
                let n = self.player_props(owner).iter().filter(|&&i| BOARD[i].kind == TileKind::Utility).count();
                self.last_roll_sum * if n >= 2 { 10 } else { 4 }
            }
            _ => {
                let h = self.houses[space];
                let mut r = t.rents[h as usize];
                // double rent on unimproved complete color set
                if h == 0 && t.group.is_some() && self.group_complete(owner, t.group.unwrap()) {
                    r *= 2;
                }
                r * multiplier.max(1)
            }
        }
    }

    /// Settle a payment. Returns true when `p` is OUT for good:
    ///  - the debt was affordable (houses auto-liquidated at half price, as
    ///    the old automatic behaviour did), or
    ///  - the player declared bankruptcy (`declare_bankruptcy`).
    ///
    /// When the debt CANNOT be settled and the player still has some capital
    /// left (properties, mortgage value), this opens `Phase::Debt` instead of
    /// killing them outright: official rules give a debtor every chance to
    /// raise money - mortgage, trade, sell buildings - and only forces
    /// bankruptcy when raising is impossible. The debt must be resolved
    /// before play continues.
    pub fn pay(&mut self, p: usize, to: Option<usize>, amount: u32, why: &str) -> bool {
        if amount == 0 { return false; }
        // Short on cash: liquidate buildings automatically (highest stack
        // first, half price) before a debt even opens. sell_house carries
        // the rule checks (even-build, and the bank house supply when a
        // hotel comes down - the old inline loop created houses out of
        // thin air); a stack the bank cannot take back is skipped, not
        // retried forever. Announce it: the sales used to appear in the
        // log BEFORE the reason, reading as a glitch.
        if self.players[p].cash < amount
            && (0..40).any(|i| self.owner[i] == Some(p) && self.houses[i] > 0)
        {
            self.log(format!("{} IS SHORT ${} ({}) - SELLS BUILDINGS TO RAISE CASH",
                self.players[p].name, amount - self.players[p].cash, why));
        }
        while self.players[p].cash < amount {
            let mut order: Vec<(u8, usize)> = (0..40)
                .filter(|&i| self.owner[i] == Some(p) && self.houses[i] > 0 && self.can_sell(p, i))
                .map(|i| (self.houses[i], i))
                .collect();
            order.sort_unstable_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
            let mut sold = false;
            for &(_, i) in &order {
                if self.sell_house(p, i) { sold = true; break; }
            }
            if !sold { break; }
        }
        if self.players[p].cash >= amount {
            // pay now; the Debt bookkeeping (phase, awaiting_end) happens
            // inside settle_debt when a debt is actually open
            self.pay_now(p, to, amount, why);
            self.settle_debt(p);
            return false;
        }
        // short on cash: is ANY way out left? Buildings (the automatic
        // liquidation may have been blocked by the even-build rule),
        // mortgages and other players' property are tradeable capital.
        let mut can_raise = (0..40).any(|i| self.owner[i] == Some(p) && self.houses[i] > 0);
        if !can_raise {
            for i in 0..40 {
                if self.owner[i] == Some(p) && !self.mortgaged[i] {
                    can_raise = true;
                    break;
                }
            }
        }
        if !can_raise {
            for i in 0..self.players.len() {
                if i != p && self.players[i].alive && i != self.current {
                    can_raise = true;
                    break;
                }
            }
        }
        // during the AI's own auction the AI is the bidder, not a trade
        // partner; while a human bid it is one (a creditor can accept a
        // property for the debt in principle - keep it simple: they can)
        if !can_raise && self.phase == Phase::Auction {
            let bidder = self.auction.as_ref().map(|a| a.turn);
            if bidder != Some(p) {
                for i in 0..self.players.len() {
                    if i != p && i != self.current && self.players[i].alive {
                        can_raise = true;
                        break;
                    }
                }
            }
        }
        if can_raise {
            // official rules: the debtor raises the money themselves
            self.debt = Some(Debt { p, amount, to, why: why.to_string() });
            self.phase = Phase::Debt;
            self.log(format!("{} OWES ${} ({}) - RAISE THE MONEY: MORTGAGE [M] OR TRADE [T], OR DECLARE BANKRUPTCY",
                self.players[p].name, amount, why));
            false
        } else {
            // no assets and no trade partners: bankruptcy is certain
            self.bankrupt_out(p, to);
            true
        }
    }

    /// The debtor declares bankruptcy themselves: everything goes to the
    /// creditor (or back to the bank). Returns the creditor seat (None =
    /// the bank) so callers can resume the right flow afterwards.
    pub fn declare_bankruptcy(&mut self) -> Option<usize> {
        let d = match self.debt.take() { Some(d) => d, None => return None };
        let to = d.to;
        self.jail_pending_move = None;
        self.bankrupt_out(d.p, to);
        to
    }

    /// After a bankruptcy (declared or forced): hand the game on. The
    /// debtor need not be the current player (a "collect from each player"
    /// card can bankrupt someone else mid-turn); in that case the current
    /// player's move is already resolved and their turn simply wraps up.
    pub fn resume_after_bankrupt(&mut self, p: usize) {
        if self.check_winner() { return; }
        if self.phase == Phase::Auction { return; } // a running auction resumes on its own
        self.phase = Phase::Roll;
        self.doubles_count = 0;
        if p == self.current {
            self.next_player();
        } else {
            self.awaiting_end = true;
        }
    }

    /// After any cash-raising action (mortgage, building sale, trade),
    /// settle the open debt automatically once the cash covers it.
    fn check_debt_settled(&mut self) {
        if self.phase == Phase::Debt {
            if let Some(d) = &self.debt {
                let (p, amt) = (d.p, d.amount);
                if self.players[p].cash >= amt {
                    self.settle_debt(p);
                }
            }
        }
    }

    /// Take everything out of a player and hand it over. `to`: creditor seat
    /// or None (the bank). The player is out of the game.
    fn bankrupt_out(&mut self, p: usize, to: Option<usize>) {
        if !self.players[p].alive { return; }
        // held Get Out of Jail Free cards are assets: they follow the
        // properties to the creditor, or return to the box
        for hc in self.jail_holders.iter_mut() {
            if *hc == Some(p) { *hc = to; }
        }
        let remaining = self.players[p].cash;
        match to {
            Some(o) => {
                self.players[o].cash += remaining;
                for i in 0..40 {
                    if self.owner[i] == Some(p) {
                        self.houses[i] = 0;
                        self.owner[i] = Some(o);
                    }
                }
            }
            None => {
                for i in 0..40 {
                    if self.owner[i] == Some(p) {
                        self.houses[i] = 0;
                        self.owner[i] = None;
                    }
                }
            }
        }
        self.players[p].cash = 0;
        self.players[p].alive = false;
        self.players[p].bankrupt_turn = self.turn_no;
        self.log(format!("*** {} IS BANKRUPT! ***", self.players[p].name));
    }

    /// Move the money and log the payment. Pure bookkeeping: no phase or
    /// debt changes (those are settle_debt's job).
    fn pay_now(&mut self, p: usize, to: Option<usize>, amount: u32, why: &str) {
        self.players[p].cash -= amount;
        match to {
            Some(o) => { self.players[o].cash += amount; }
            None if self.rules.free_parking == FreeParkingRule::TaxPot => {
                // house rule: taxes/fines/fees never reach the bank, they
                // collect in the free-parking pot instead
                self.pot += amount;
            }
            None => {}
        }
        self.log(format!("{} PAYS ${} {}{}", self.players[p].name, amount, why,
            match to { Some(o) => format!(" TO {}", self.players[o].name), None => String::new() }));
    }

    /// The debt is settled (cash covers it): move the money to the creditor
    /// (or the tax pot for bank debts), return play to Phase::Roll and wrap
    /// up the interrupted turn.
    fn settle_debt(&mut self, p: usize) {
        let Some(d) = self.debt.take() else { return };
        // Belt-and-braces: every caller gates on cash >= amount. If that
        // ever breaks, keep the debt open rather than underflow - or, worse,
        // silently forgive it (the old bug: settling never moved money).
        if self.players[d.p].cash < d.amount {
            self.debt = Some(d);
            return;
        }
        self.pay_now(d.p, d.to, d.amount, &d.why);
        self.phase = Phase::Roll;
        // a deferred jail-fine move resumes now that the money is raised
        if let Some(dest) = self.jail_pending_move.take() {
            self.move_player(p, dest);
            self.resolve_tile(p, 0);
            self.after_move(false);
            return;
        }
        // the debt interrupted this player's move: once paid the turn is
        // wrapped up (trade/mortgage/build time, then END TURN). While an
        // auction or a buy decision is still pending (auction winner pays
        // its bid; a rent debt can coincide with a buy via a card), the
        // turn resumes where it left off.
        if self.auction.is_none() {
            self.awaiting_end = true;
        }
    }

    /// Cash on hand + mortgage value of every unmortgaged property +
    /// building sales: how much money the player could still raise.
    pub fn raisable(&self, p: usize) -> i64 {
        let mut v = self.players[p].cash as i64;
        for i in 0..40 {
            if self.owner[i] == Some(p) {
                if !self.mortgaged[i] { v += BOARD[i].price as i64 / 2; }
                let h = self.houses[i];
                // hotel (5) counts as 4 houses for sale value; 0..4 are houses
                let hval = if h == 5 { 4 } else { h as i64 };
                v += hval * (BOARD[i].house_cost as i64 / 2);
            }
        }
        v
    }

    pub fn send_to_jail(&mut self, p: usize) {
        let name = self.players[p].name.clone();
        let pl = &mut self.players[p];
        pl.pos = 10;
        pl.in_jail = true;
        pl.jail_turns = 0;
        self.log(format!("{} IS SENT TO JAIL!", name));
    }

    pub fn move_player(&mut self, p: usize, steps: usize) {
        let old = self.players[p].pos;
        let np = (old + steps) % 40;
        self.players[p].pos = np;
        if np < old {
            self.players[p].cash += 200;
            self.log(format!("{} PASSES GO AND COLLECTS $200", self.players[p].name));
        }
    }

    pub fn roll_dice(&mut self) -> [u32; 2] {
        let a = (self.rng.next(6) + 1) as u32;
        let b = (self.rng.next(6) + 1) as u32;
        self.dice = [a, b];
        self.last_roll_sum = a + b;
        [a, b]
    }

    /// Roll for the current player. Handles jail logic.
    pub fn roll(&mut self) {
        // while END TURN is pending the player must end first - no second roll
        if self.awaiting_end { return; }
        // no rolling while a buy decision, an auction or a debt is open
        if self.phase == Phase::Buy || self.phase == Phase::Auction || self.phase == Phase::Debt || self.phase == Phase::GameOver { return; }
        let p = self.current;
        let in_jail = self.players[p].in_jail;
        let [a, b] = self.roll_dice();
        let dbl = a == b;
        self.log(format!("{} ROLLS {} + {} = {}{}", self.players[p].name, a, b, a + b,
            if dbl { " (DOUBLES!)" } else { "" }));

        if in_jail {
            self.players[p].jail_turns += 1;
            if dbl {
                self.players[p].in_jail = false;
                self.players[p].jail_turns = 0;
                self.log(format!("{} ROLLS DOUBLES AND GETS OUT OF JAIL", self.players[p].name));
                self.move_player(p, (a + b) as usize);
                self.resolve_tile(p, 0);
                self.after_move(dbl);
            } else if self.players[p].jail_turns >= 3 {
                self.log(format!("{} MUST PAY $50 FINE AND LEAVE JAIL", self.players[p].name));
                self.players[p].in_jail = false;
                self.players[p].jail_turns = 0;
                if self.pay(p, None, 50, "JAIL FINE") {
                    self.finish_jail_bankrupt();
                    return;
                }
                // the fine may have opened Phase::Debt: the move the fine
                // unlocks is deferred until the money is raised (settle_debt)
                if self.phase == Phase::Debt {
                    self.jail_pending_move = Some((a + b) as usize);
                    return;
                }
                self.move_player(p, (a + b) as usize);
                self.resolve_tile(p, 0);
                self.after_move(false);
            } else {
                self.log(format!("{} STAYS IN JAIL (TRY {} OF 3)", self.players[p].name, self.players[p].jail_turns));
                self.after_move(false);
            }
            return;
        }

        self.move_player(p, (a + b) as usize);
        self.resolve_tile(p, 0);
        self.after_move(dbl);
    }

    fn finish_jail_bankrupt(&mut self) {
        if self.check_winner() { return; }
        self.phase = Phase::Roll;
        self.doubles_count = 0;
        self.next_player();
    }

    fn after_move(&mut self, dbl: bool) {
        // if phase changed to Buy, stop here (waiting for decision); the same
        // goes for a Debt the move may have opened (the debtor resolves it
        // before play continues)
        if self.phase == Phase::Buy || self.phase == Phase::Auction
            || self.phase == Phase::Debt || self.phase == Phase::GameOver { return; }
        let p = self.current;
        // went bankrupt while resolving the tile (tax, rent, card): the turn
        // must never wait for a dead player - hand over immediately, which
        // also triggers the winner check (last man standing wins)
        if !self.players[p].alive {
            self.phase = Phase::Roll;
            self.doubles_count = 0;
            self.next_player();
            return;
        }
        if dbl && !self.players[p].in_jail && self.players[p].alive {
            self.doubles_count += 1;
            if self.doubles_count >= 3 {
                self.log(format!("{} ROLLED 3 DOUBLES - STRAIGHT TO JAIL!", self.players[p].name));
                self.send_to_jail(p);
                self.doubles_count = 0;
                self.phase = Phase::Roll;
                self.next_player();
                return;
            }
            self.log(format!("{} ROLLS AGAIN!", self.players[p].name));
            self.phase = Phase::Roll;
        } else {
            self.doubles_count = 0;
            self.phase = Phase::Roll;
            // the turn does not pass automatically: the player keeps the
            // floor to trade / mortgage / build and ends it with END TURN
            self.awaiting_end = true;
        }
    }

    /// End the current turn explicitly (only valid while awaiting_end).
    pub fn end_turn(&mut self) {
        if self.phase != Phase::Roll || !self.awaiting_end { return; }
        let name = self.players[self.current].name.clone();
        self.awaiting_end = false;
        self.log(format!("{} ENDS THEIR TURN.", name));
        self.next_player();
    }

    pub fn next_player(&mut self) {
        if self.check_winner() { return; }
        self.awaiting_end = false;
        self.turn_no += 1;
        // sudden death: without trading, a 2-player game where all property
        // is split can circulate rent forever. Classic house rule keeps it
        // finite: after 500 turns the wealthiest player wins.
        if self.turn_no >= 500 && self.phase != Phase::GameOver {
            let mut best: Option<(usize, i64)> = None;
            for i in 0..self.players.len() {
                if !self.players[i].alive { continue; }
                let worth = self.net_worth(i);
                if best.map_or(true, |(_, w)| worth > w) { best = Some((i, worth)); }
            }
            if let Some((w, worth)) = best {
                self.log(format!("SUDDEN DEATH AFTER 500 TURNS - {} WINS WITH ${} NET WORTH!", self.players[w].name, worth));
                self.winner = Some(w);
                self.phase = Phase::GameOver;
                return;
            }
        }
        let n = self.players.len();
        let mut i = (self.current + 1) % n;
        let mut guard = 0;
        while !self.players[i].alive && guard < n {
            i = (i + 1) % n;
            guard += 1;
        }
        self.current = i;
        let pl = &self.players[i];
        if pl.in_jail {
            self.log(format!("{} IS IN JAIL. [J] PAY $50 OR [SPACE] ROLL FOR DOUBLES", pl.name));
        } else {
            self.log(format!("{}'S TURN", pl.name));
        }
    }

    /// cash + face value of owned properties + built value
    pub fn net_worth(&self, p: usize) -> i64 {
        let mut worth = self.players[p].cash.max(0) as i64;
        for (s, &o) in self.owner.iter().enumerate() {
            if o == Some(p) {
                worth += BOARD[s].price as i64;
                let h = self.houses[s];
                if h > 0 { worth += h as i64 * 50; } // house + hotel value
            }
        }
        worth
    }

    pub fn check_winner(&mut self) -> bool {
        let alive: Vec<usize> = (0..self.players.len()).filter(|&i| self.players[i].alive).collect();
        if alive.len() <= 1 {
            self.winner = alive.first().copied();
            self.phase = Phase::GameOver;
            match self.winner {
                Some(w) => self.log(format!("!!! {} WINS MONOPOLY !!!", self.players[w].name)),
                None => self.log("EVERYONE WENT BANKRUPT. NO WINNER.".to_string()),
            }
            return true;
        }
        false
    }

    /// Resolve landing on a tile. depth guards card chains.
    pub fn resolve_tile(&mut self, p: usize, depth: u32) {
        if !self.players[p].alive { return; }
        let space = self.players[p].pos;
        let t = &BOARD[space];
        match t.kind {
            TileKind::Go => {
                // the normal pass-GO salary is paid by move_player on the
                // wrap; the house rule adds an EXTRA $200 for landing on it
                if self.rules.go_landing_bonus {
                    self.players[p].cash += 200;
                    self.log(format!("{} LANDS ON GO: EXTRA $200!", self.players[p].name));
                }
            }
            TileKind::Jail => {}
            TileKind::FreeParking => match self.rules.free_parking {
                FreeParkingRule::Official => {}
                FreeParkingRule::TaxPot => {
                    if self.pot > 0 {
                        let take = self.pot;
                        self.pot = 0;
                        self.players[p].cash += take;
                        self.log(format!("{} COLLECTS THE FREE PARKING POT: ${}", self.players[p].name, take));
                    } else {
                        self.log(format!("{} LANDS ON FREE PARKING - THE POT IS EMPTY", self.players[p].name));
                    }
                }
                FreeParkingRule::BankBonus => {
                    self.players[p].cash += FREE_PARKING_BONUS;
                    self.log(format!("{} COLLECTS ${} FROM THE BANK (FREE PARKING)", self.players[p].name, FREE_PARKING_BONUS));
                }
            },
            TileKind::Tax => {
                if self.pay(p, None, t.price, t.name.to_lowercase().as_str()) { self.bankrupt_end(p); }
            }
            TileKind::GoToJail => {
                self.send_to_jail(p);
            }
            TileKind::Property | TileKind::Railroad | TileKind::Utility => {
                match self.owner[space] {
                    None => {
                        // official rules: a human may bid to buy even when short
                        // on cash - the money can come from mortgages or trades
                        // while the popup is up. Only an AI decides on its own
                        // and skips properties it plainly cannot afford.
                        if self.players[p].is_ai() && t.price > self.players[p].cash {
                            self.log(format!("{} DECIDES NOT TO BUY {} (CANNOT AFFORD)", self.players[p].name, t.name));
                        } else if self.players[p].is_ai() {
                            if self.ai_wants_buy(p, space) {
                                // buy directly: roll() will run after_move once
                                self.buy_at(p, space);
                            } else {
                                self.log(format!("{} DECIDES NOT TO BUY {}", self.players[p].name, t.name));
                                // official rules: a declined property is auctioned
                                if self.rules.auctions {
                                    self.start_auction(space);
                                }
                            }
                        } else {
                            self.phase = Phase::Buy;
                            self.buy_space = Some(space);
                            self.log(format!("{} IS FOR SALE: ${}. [B] BUY OR [P] PASS", t.name, t.price));
                        }
                    }
                    Some(o) if o == p => {}
                    Some(o) => {
                        let mult = 1;
                        let rent = self.rent_of(space, mult);
                        if self.pay(p, Some(o), rent, &format!("RENT ON {}", t.name)) {
                            self.bankrupt_end_to(p, o);
                        }
                    }
                }
            }
            TileKind::Chance | TileKind::Chest => {
                if depth > 3 { return; }
                self.draw_card(p, t.kind == TileKind::Chance, depth);
            }
        }
    }

    fn bankrupt_end(&mut self, p: usize) {
        // handled via check in after_move; ensure phase transitions cleanly
        if !self.players[p].alive { self.players[p].cash = 0; }
    }

    fn bankrupt_end_to(&mut self, _p: usize, _o: usize) {}

    /// Pure purchase: pay, take ownership, log. No phase/turn side effects.
    fn buy_at(&mut self, p: usize, space: usize) {
        let t = BOARD[space];
        if self.owner[space].is_some() || self.players[p].cash < t.price { return; }
        self.players[p].cash -= t.price;
        self.owner[space] = Some(p);
        self.log(format!("{} BUYS {} FOR ${}", self.players[p].name, t.name, t.price));
        // check if this completes a group
        if let Some(g) = t.group {
            if self.group_complete(p, g) {
                self.log(format!("{} NOW OWNS THE COMPLETE {} GROUP!", self.players[p].name, g.name()));
            }
        }
    }

    /// Whether the current buy decision can be paid for right now.
    pub fn can_buy_now(&self) -> bool {
        match self.buy_space {
            Some(s) => self.players[self.current].cash >= BOARD[s].price,
            None => false,
        }
    }

    pub fn do_buy(&mut self, p: usize) {
        // only take the decision when the cash is actually there: clicking
        // BUY while short on cash must keep the popup open (the money can
        // still come from mortgages or trades)
        let space = match self.buy_space {
            Some(s) if self.players[p].cash >= BOARD[s].price => s,
            _ => return,
        };
        self.buy_space = None;
        self.buy_at(p, space);
        self.phase = Phase::Roll;
        let dbl = self.dice[0] == self.dice[1];
        self.after_move(dbl);
    }

    pub fn pass_buy(&mut self) {
        let space = self.buy_space.take();
        self.log("PLAYER DECIDES TO PASS.".to_string());
        // official rules: declining to buy sends the property to auction
        // (unless the table agreed on "no auctions")
        if self.rules.auctions {
            if let Some(s) = space {
                if self.owner[s].is_none() {
                    self.start_auction(s);
                    return;
                }
            }
        }
        self.phase = Phase::Roll;
        let dbl = self.dice[0] == self.dice[1];
        self.after_move(dbl);
    }

    /// Start an auction for `space`: bidding opens one seat left of the
    /// current player and cycles; everybody (including the decliner) may
    /// bid or pass out.
    pub fn start_auction(&mut self, space: usize) {
        self.phase = Phase::Auction;
        let turn = self.next_alive_after(self.current);
        self.auction = Some(Auction { space, high_bid: 0, high_bidder: None, turn, out: Vec::new() });
        self.log(format!("AUCTION: {} GOES UNDER THE HAMMER!", BOARD[space].name));
    }

    fn next_alive_after(&self, p: usize) -> usize {
        let n = self.players.len();
        for i in 1..=n {
            let s = (p + i) % n;
            if self.players[s].alive { return s; }
        }
        p
    }

    /// One auction turn: `Some(bid)` raises (or opens) the bid, `None`
    /// passes out. Only the seat whose turn it is may act, bids must beat
    /// the high bid by AUCTION_STEP and never exceed the bidder's cash.
    /// Returns false when the action was illegal.
    pub fn auction_action(&mut self, p: usize, amount: Option<u32>) -> bool {
        let Some(mut a) = self.auction.clone() else { return false };
        if self.phase != Phase::Auction { return false; }
        if a.turn != p || !self.players[p].alive || a.out.contains(&p) { return false; }
        if let Some(bid) = amount {
            let min = if a.high_bid == 0 { AUCTION_STEP } else { a.high_bid + AUCTION_STEP };
            if bid < min || bid > self.players[p].cash { return false; }
            a.high_bid = bid;
            a.high_bidder = Some(p);
            self.log(format!("{} BIDS ${} ON {}", self.players[p].name, bid, BOARD[a.space].name));
        } else {
            a.out.push(p);
            self.log(format!("{} PASSES OUT OF THE AUCTION", self.players[p].name));
        }
        let remaining: Vec<usize> = (0..self.players.len())
            .filter(|&i| self.players[i].alive && !a.out.contains(&i)).collect();
        if remaining.len() <= 1 {
            self.finish_auction(&a);
            return true;
        }
        let mut nxt = self.next_alive_after(a.turn);
        // cycle through the players who did not pass out; re-bidding is
        // legal so a seat may be asked again (the high bid only moves UP).
        // A seat that dropped out mid-auction is handled by the server: the
        // disconnect handler passes the auction turn on, so this loop can
        // never spin on a silent seat.
        while !remaining.contains(&nxt) { nxt = self.next_alive_after(nxt); }
        // turn back around to the highest bidder: nobody wants to raise more
        if Some(nxt) == a.high_bidder {
            self.finish_auction(&a);
            return true;
        }
        a.turn = nxt;
        self.auction = Some(a);
        true
    }

    /// Close the auction: the highest bidder pays the bank and takes the
    /// title deed; with no bids at all the property stays unsold. The turn
    /// that was interrupted by the auction then resumes (END TURN still
    /// has to be pressed).
    fn finish_auction(&mut self, a: &Auction) {
        match a.high_bidder {
            Some(w) if a.high_bid > 0 => {
                let t = BOARD[a.space];
                self.players[w].cash -= a.high_bid;
                self.owner[a.space] = Some(w);
                self.log(format!("{} WINS THE AUCTION FOR ${} ON {}!", self.players[w].name, a.high_bid, t.name));
                if let Some(g) = t.group {
                    if self.group_complete(w, g) {
                        self.log(format!("{} NOW OWNS THE COMPLETE {} GROUP!", self.players[w].name, g.name()));
                    }
                }
            }
            _ => self.log(format!("AUCTION FAILED: {} STAYS UNSOLD.", BOARD[a.space].name)),
        }
        self.auction = None;
        self.phase = Phase::Roll;
        self.awaiting_end = true;
    }

    /// What an AI is willing to pay for `space` at most: list price plus
    /// group synergy, never above its cash.
    fn ai_auction_cap(&self, p: usize, space: usize) -> u32 {
        let t = &BOARD[space];
        let mut cap = t.price + t.price / 2;
        if let Some(g) = t.group {
            let mine = (0..40).filter(|&i| BOARD[i].group == Some(g) && self.owner[i] == Some(p)).count();
            cap += (mine as u32) * (t.price / 4);
        }
        cap.min(self.players[p].cash)
    }

    fn ai_wants_buy(&mut self, p: usize, space: usize) -> bool {
        let t = &BOARD[space];
        let cash = self.players[p].cash;
        let price = t.price;
        // keep a reserve; buy more aggressively early, and for group synergies
        let reserve = if self.turn_no < 30 { 50 } else { 150 };
        let mut want = cash >= price + reserve;
        // synergy: completing or extending a group is worth it
        if let Some(g) = t.group {
            let mine = (0..40).filter(|&i| BOARD[i].group == Some(g) && self.owner[i] == Some(p)).count();
            let total = (0..40).filter(|&i| BOARD[i].group == Some(g)).count();
            let others = total - mine;
            if others == 0 && cash >= price + 30 { want = true; }
            else if mine >= 1 && cash >= price + 60 { want = true; }
        }
        if t.kind == TileKind::Railroad && cash >= price + 40 { want = true; }
        want
    }

    fn draw_card(&mut self, p: usize, chance: bool, depth: u32) {
        let (text, effect) = if chance {
            let i = self.chance_idx % self.chance_deck.len();
            self.chance_idx += 1;
            self.chance_deck[i].clone()
        } else {
            let i = self.chest_idx % self.chest_deck.len();
            self.chest_idx += 1;
            self.chest_deck[i].clone()
        };
        let deck = if chance { "CHANCE" } else { "COMMUNITY CHEST" };
        self.log(format!("{} CARD: {}", deck, text));
        match effect {
            CardEffect::Collect(a) => { self.players[p].cash += a; self.log(format!("{} COLLECTS ${}", self.players[p].name, a)); }
            CardEffect::Pay(a) => { if self.pay(p, None, a, "CARD FEE") { self.bankrupt_end(p); } }
            CardEffect::CollectEach(a) => {
                for i in 0..self.players.len() {
                    if i != p && self.players[i].alive {
                        self.pay(i, Some(p), a, &format!("{} CARD", deck));
                        // a payer short on cash opens Phase::Debt: stop here,
                        // the debt is resolved before play continues (the
                        // remaining payers settle when the turn resumes)
                        if self.phase == Phase::Debt { break; }
                    }
                }
            }
            CardEffect::PayEach(a) => {
                for i in 0..self.players.len() {
                    if i != p && self.players[i].alive {
                        if self.pay(p, Some(i), a, &format!("{} CARD", deck)) { self.bankrupt_end(p); break; }
                        // short on cash: the debt opens, stop paying further
                        if self.phase == Phase::Debt { break; }
                    }
                }
            }
            CardEffect::MoveTo(s) => {
                self.players[p].pos = s;
                if s == 0 { self.players[p].cash += 200; self.log(format!("{} COLLECTS $200 FOR GO", self.players[p].name)); }
                self.resolve_tile(p, depth + 1);
            }
            CardEffect::GoBack(n) => {
                let old = self.players[p].pos;
                self.players[p].pos = (old + 40 - n) % 40;
                self.resolve_tile(p, depth + 1);
            }
            CardEffect::NearestRailroad => {
                for step in 1..=40 {
                    let s = (self.players[p].pos + step) % 40;
                    if BOARD[s].kind == TileKind::Railroad {
                        self.players[p].pos = s;
                        match self.owner[s] {
                            None => self.try_buy_or_nothing(p, s, false),
                            Some(o) if o != p => {
                                let r = self.rent_of(s, 2);
                                if self.pay(p, Some(o), r, "DOUBLE RENT ON RAILROAD") { self.bankrupt_end(p); }
                            }
                            _ => {}
                        }
                        return;
                    }
                }
            }
            CardEffect::NearestUtility => {
                for step in 1..=40 {
                    let s = (self.players[p].pos + step) % 40;
                    if BOARD[s].kind == TileKind::Utility {
                        self.players[p].pos = s;
                        match self.owner[s] {
                            None => self.try_buy_or_nothing(p, s, true),
                            Some(o) if o != p => {
                                let r = self.last_roll_sum * 10;
                                if self.pay(p, Some(o), r, "10X DICE RENT ON UTILITY") { self.bankrupt_end_to(p, o); }
                            }
                            _ => {}
                        }
                        return;
                    }
                }
            }
            CardEffect::RepairsPerHouse(hh, hl) => {
                let mut total = 0;
                for i in 0..40 {
                    if self.owner[i] == Some(p) {
                        total += match self.houses[i] {
                            0 | 1 | 2 | 3 => self.houses[i] as u32 * hh,
                            4 => hl,
                            _ => 0,
                        };
                    }
                }
                if total > 0 && self.pay(p, None, total, "FOR REPAIRS") { self.bankrupt_end(p); }
                else if total == 0 { self.log("NO REPAIRS NEEDED.".to_string()); }
            }
            CardEffect::Jail => {
                self.send_to_jail(p);
            }
            CardEffect::GetOutOfJail => {
                if let Some(s) = self.jail_holders.iter().position(|h| h.is_none()) {
                    self.jail_holders[s] = Some(p);
                }
                self.log(format!("{} KEEPS THE GET OUT OF JAIL FREE CARD", self.players[p].name));
            }
        }
    }

    /// Handle landing on an unowned property/railroad/utility via a card.
    /// AI decides immediately; humans get a buy decision.
    fn try_buy_or_nothing(&mut self, p: usize, s: usize, _util: bool) {
        let t = &BOARD[s];
        if self.players[p].is_ai() && t.price > self.players[p].cash {
            self.log(format!("{} DECIDES NOT TO BUY {} (CANNOT AFFORD)", self.players[p].name, t.name));
            return;
        }
        if self.players[p].is_ai() {
            if self.ai_wants_buy(p, s) { self.buy_at(p, s); }
            else { self.log(format!("{} DECIDES NOT TO BUY {}", self.players[p].name, t.name)); }
        } else {
            // humans get the full buy decision even when short on cash:
            // mortgage or trade to raise the money, then BUY
            self.phase = Phase::Buy;
            self.buy_space = Some(s);
            self.log(format!("{} IS FOR SALE: ${}. [B] BUY OR [P] PASS", t.name, t.price));
        }
    }

    pub fn pay_jail_fee(&mut self) {
        let p = self.current;
        // a debt blocks everything: resolve it before paying the fine
        if self.phase == Phase::Debt { return; }
        if self.players[p].in_jail && self.players[p].cash >= 50 {
            self.players[p].cash -= 50;
            // fines feed the pot under the TaxPot house rule, like every
            // other bank payment (the old direct deduction made it vanish)
            if self.rules.free_parking == FreeParkingRule::TaxPot { self.pot += 50; }
            self.players[p].in_jail = false;
            self.players[p].jail_turns = 0;
            self.log(format!("{} PAYS $50 AND LEAVES JAIL", self.players[p].name));
            // then rolls normally this turn
        } else if self.jail_cards(p) > 0 {
            if let Some(s) = self.jail_holders.iter().position(|h| *h == Some(p)) {
                self.jail_holders[s] = None;
            }
            self.players[p].in_jail = false;
            self.players[p].jail_turns = 0;
            self.log(format!("{} USES A GET OUT OF JAIL FREE CARD", self.players[p].name));
        }
    }

    pub fn has_jail_options(&self) -> bool {
        let p = &self.players[self.current];
        p.in_jail && (p.cash >= 50 || self.jail_cards(self.current) > 0)
    }

    /// Number of "Get Out of Jail Free" cards player `p` is keeping.
    pub fn jail_cards(&self, p: usize) -> u32 {
        self.jail_holders.iter().filter(|h| **h == Some(p)).count() as u32
    }
}

// ---------- AI turn policy ----------

impl Game {
    /// Decide the AI's next single action. Returns what main loop should do.
    pub fn ai_next_action(&mut self) {
        let p = self.current;
        match self.phase {
            Phase::Debt => {
                // the debtor raises what it can. Official order: buildings
                // go back to the bank first (half price), then mortgages;
                // a trade is offered when those do not cover it. The debtor
                // need not be the current player (a rent debt can open
                // during another player's move) - the seat that owes acts.
                let Some(d) = self.debt.clone() else { return };
                let p = d.p;
                if self.players[p].cash >= d.amount {
                    self.settle_debt(p);
                    return;
                }
                // sell one building per action (highest stack first, the
                // even-build gate in can_sell keeps the rule honest). A
                // stack the bank cannot take back (hotel down with no house
                // supply) is skipped instead of retried forever - the old
                // code re-picked the same failing stack every tick and the
                // game hung.
                let mut order: Vec<(u8, usize)> = (0..40)
                    .filter(|&i| self.owner[i] == Some(p) && self.houses[i] > 0 && self.can_sell(p, i))
                    .map(|i| (self.houses[i], i))
                    .collect();
                order.sort_unstable_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
                for &(_, i) in &order {
                    if self.sell_house(p, i) { return; }
                }
                // mortgage everything unmortgaged (one per action so the
                // player sees it happen step by step)
                for i in 0..40 {
                    if self.can_mortgage(p, i) {
                        self.mortgage_property(p, i);
                        return;
                    }
                }
                // still short: try to trade a property for cash with a player
                // who can pay (only unmortgaged, no buildings)
                if self.players[p].cash < d.amount {
                    let props = self.player_props(p);
                    for &s in &props {
                        if self.mortgaged[s] || self.houses[s] > 0 { continue; }
                        for o in 0..self.players.len() {
                            if o == p || !self.players[o].alive { continue; }
                            if self.players[o].cash < d.amount.saturating_sub(self.players[p].cash) { continue; }
                            if self.ai_trade_accepts(o, p, &[s], &[], 0, d.amount - self.players[p].cash, 0, 0) {
                                self.exec_trade(p, o, &[s], &[], 0, d.amount - self.players[p].cash, 0, 0);
                                if self.players[p].cash >= d.amount { self.settle_debt(p); }
                                return;
                            }
                        }
                    }
                }
                // nothing left to raise: declare bankruptcy yourself
                if self.players[p].cash < d.amount {
                    self.declare_bankruptcy();
                    self.resume_after_bankrupt(p);
                }
            }
            Phase::Buy => {
                if let Some(space) = self.buy_space {
                    if self.ai_wants_buy(p, space) { self.do_buy(p); } else { self.pass_buy(); }
                }
            }
            Phase::Auction => {
                // only the seat whose bidding turn it is may act; humans do
                // it through the auction panel, the AI here
                let Some(a) = self.auction.clone() else { self.phase = Phase::Roll; return; };
                let t = a.turn;
                if !self.players[t].is_ai() { return; }
                let cap = self.ai_auction_cap(t, a.space);
                let min = if a.high_bid == 0 { AUCTION_STEP } else { a.high_bid + AUCTION_STEP };
                if a.high_bidder != Some(t) && min <= cap {
                    let bid = min.min(cap);
                    self.auction_action(t, Some(bid));
                } else {
                    self.auction_action(t, None);
                }
            }
            Phase::Roll => {
                if self.awaiting_end {
                    // move resolved: hand the turn over, the AI is done here
                    self.end_turn();
                    return;
                }
                // a debt may have opened during the AI's own move resolution:
                // the Debt arm above handles it on the next tick
                let pl = &self.players[p];
                if pl.in_jail {
                    // pay jail fee if rich or late game; else try doubles
                    if (pl.cash > 300 || self.turn_no > 60) && (pl.cash >= 50 || self.jail_cards(p) > 0) {
                        self.pay_jail_fee();
                        self.roll();
                    } else if self.jail_cards(p) > 0 {
                        self.pay_jail_fee();
                        self.roll();
                    } else {
                        self.roll();
                    }
                } else {
                    self.roll();
                }
                // after rolling, AI builds if it can (only if still its turn)
                if self.phase != Phase::GameOver && self.current == p && self.players[p].alive {
                    self.ai_build();
                }
            }
            Phase::GameOver => {}
        }
    }
}

#[derive(Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum Language {
    #[default]
    English,
    Dutch,
    British,
    German,
}

impl Language {
    pub fn cur(&self) -> &'static str {
        match self {
            Language::English => "$",
            Language::Dutch => "EUR ",
            Language::British => "GBP ",
            Language::German => "EUR ",
        }
    }
    pub fn name(&self) -> &'static str {
        match self {
            Language::English => "US",
            Language::Dutch => "NL",
            Language::British => "UK",
            Language::German => "DE",
        }
    }
    pub fn next(&self) -> Language {
        match self {
            Language::English => Language::Dutch,
            Language::Dutch => Language::British,
            Language::British => Language::German,
            Language::German => Language::English,
        }
    }
}

/// Optional house rules. Defaults follow the official rules; every flag is a
/// deviation a table can agree on. The server lobby and the local start menu
/// both edit the same struct, and it travels with the game state so all
/// clients see (and the server enforces) the very same rules.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rules {
    /// Official: a property its landing player declines is auctioned to the
    /// highest bidder (everyone, including the decliner, may bid).
    pub auctions: bool,
    /// House rule: landing exactly on GO pays an EXTRA $200 on top of the
    /// normal pass-GO salary.
    pub go_landing_bonus: bool,
    /// House rule: ignore the bank supply cap (32 houses / 12 hotels).
    pub unlimited_housing: bool,
    /// House rule: allow uneven building - skip the official even-build
    /// rule that no lot in a colour group may differ by more than one
    /// building from its mates. Off by default: official even-build applies.
    #[serde(default)]
    pub allow_uneven_build: bool,
    /// House rule: what landing on FREE PARKING means. Default: tax pot.
    #[serde(default)]
    pub free_parking: FreeParkingRule,
}

/// What landing on FREE PARKING means. A house-rule choice the users pick
/// in the rules menu (local AND network games); it travels with the game
/// state so all clients see the same rule and the server enforces it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum FreeParkingRule {
    /// House rule (default): taxes, fines and fees collect in a pot in the
    /// middle of the board; landing on FREE PARKING collects the pot.
    #[default]
    TaxPot,
    /// Official rules: nothing happens on FREE PARKING.
    Official,
    /// House rule: landing on FREE PARKING pays a fixed amount from the bank.
    BankBonus,
}

/// Fixed bank payout for FreeParkingRule::BankBonus.
pub const FREE_PARKING_BONUS: u32 = 200;

impl Default for Rules {
    fn default() -> Self {
        Rules { auctions: true, go_landing_bonus: false, unlimited_housing: false, allow_uneven_build: false, free_parking: FreeParkingRule::TaxPot }
    }
}

/// Minimum bid step and the bank supply limits (official rules).
pub const AUCTION_STEP: u32 = 10;
pub const HOUSE_SUPPLY: u32 = 32;
pub const HOTEL_SUPPLY: u32 = 12;

/// Tile data is language-independent (amounts stay the same in every
/// language; only the board print and currency symbol differ).
pub fn get_board(_lang: Language) -> &'static [Tile; 40] {
    &BOARD
}
