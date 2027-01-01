// Money-conservation audit: runs full AI-vs-AI games and, after every
// single AI action, checks that
//   (a) no player's cash wrapped around (u32 underflow guard),
//   (b) a debt that got resolved actually moved money to the creditor /
//       the tax pot - i.e. debts are not silently forgiven,
//   (c) every "$" line in the freshly appended log entries accounts for
//       the exact change in total money (sum of all cash + pot), and
//   (d) bankrupt players left with $0 and no property.
// Any mismatch fails with seed + log excerpt so the leak is reproducible.

use monopoly3d_lib::game::{BOARD, Game, Kind, Phase};

fn total(g: &Game) -> i64 {
    g.players.iter().map(|p| p.cash as i64).sum::<i64>() + g.pot as i64
}

/// Parse the first "$<digits>" amount in a log line.
fn amount(l: &str) -> Option<i64> {
    let i = l.find('$')? + 1;
    let rest = &l[i..];
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() { None } else { digits.parse().ok() }
}

/// Expected change of (sum of all cash + pot) for one log line, given the
/// TaxPot house rule (Game::new defaults). None = a "$" line the ledger
/// does not know about - that itself is a test failure.
fn line_delta(l: &str) -> Option<i64> {
    // card text banners ("CHANCE CARD: BANK PAYS YOU DIVIDEND OF $50"):
    // the announcement itself moves no money; the effect logs separately
    if l.contains(" CARD: ") { return Some(0); }
    // bank -> player (money created)
    if l.contains("PASSES GO AND COLLECTS") { return Some(200); }
    if l.contains("LANDS ON GO: EXTRA") { return Some(200); }
    if l.contains("COLLECTS $200 FOR GO") { return Some(200); }
    // pot -> player (total unchanged) - must be checked BEFORE generic COLLECTS
    if l.contains("COLLECTS THE FREE PARKING POT") { return Some(0); }
    if l.contains("FROM THE BANK (FREE PARKING)") { return amount(l); }
    if l.contains("COLLECTS $") { return amount(l); }
    // player -> bank (money destroyed)
    if l.contains(" BUYS ") { return amount(l).map(|v| -v); }
    if l.contains("WINS THE AUCTION FOR $") { return amount(l).map(|v| -v); }
    if l.contains("UNMORTGAGES") { return amount(l).map(|v| -v); }
    if l.contains("BUILDS ") {
        // "PLAYER BUILDS A HOUSE ON <NAME> (N HOUSE)" / "... BUILDS HOTEL ON <NAME> ..."
        let s = l.find(" ON ")? + 4;
        let e = s + l[s..].find(" (")?;
        let name = &l[s..e];
        let cost = BOARD.iter().find(|t| t.name == name).map(|t| t.house_cost as i64)?;
        return Some(-cost);
    }
    // bank -> player (building sale / mortgage proceeds)
    if l.contains("SELLS THE HOTEL ON") || l.contains("SELLS A HOUSE ON") { return amount(l); }
    if l.contains("MORTGAGES") { return amount(l); }
    // transfers and banners: total unchanged
    if l.contains("PAYS $") {
        // "PAYS $X <why> TO PLAYER Y" moves player->player; without a TO it
        // is a bank payment: TaxPot routes it to the pot (total unchanged).
        if l.contains(" TO ") { return Some(0); }
        return Some(0); // TaxPot default: cash -> pot
    }
    if l.contains("TRADE OK") { return Some(0); }       // player <-> player
    if l.contains("BIDS $") { return Some(0); }         // paid only on win
    if l.contains("OWES $") { return Some(0); }         // debt banner
    if l.contains("MUST PAY $") { return Some(0); }     // banner; pay() logs separately
    if l.contains("IS FOR SALE: $") { return Some(0); }
    if l.contains("[J] PAY $") { return Some(0); }
    if l.contains("IS SHORT $") { return Some(0); }     // banner; sales log separately
    if l.contains("NET WORTH!") { return Some(0); }     // sudden-death banner
    if l.contains('$') { None } else { Some(0) }
}

#[test]
fn money_conservation_audit() {
    let mut failures: Vec<String> = Vec::new();
    for seed in 1..=40u64 {
        let count = match seed % 3 { 0 => 2, 1 => 4, _ => 3 };
        let mut g = Game::new([Kind::Ai; 4], count, seed);
        let mut last_len = g.log.len();
        let mut guard = 0u64;
        while g.phase != Phase::GameOver && guard < 400_000 {
            guard += 1;
            let before_total = total(&g);
            let before_debt = g.debt.clone();
            let before_cash: Vec<u32> = g.players.iter().map(|p| p.cash).collect();
            let before_pot = g.pot;
            g.ai_next_action();
            let new_lines: Vec<String> =
                if g.log.len() > last_len { g.log[last_len..].to_vec() } else { vec![] };
            last_len = g.log.len();

            // (a) no wrap-around
            for (i, p) in g.players.iter().enumerate() {
                if p.cash >= 1_000_000 {
                    failures.push(format!("seed {seed} step {guard}: seat {i} cash wrapped to {}", p.cash));
                }
            }
            // (b) a resolved debt must have moved money
            if let Some(d) = before_debt {
                if g.debt.is_none() && g.players[d.p].alive {
                    let traded = new_lines.iter().any(|l| l.contains("TRADE OK"));
                    let bankrupt = new_lines.iter().any(|l| l.contains("IS BANKRUPT"));
                    if !traded && !bankrupt {
                        match d.to {
                            Some(o) => {
                                let got = g.players[o].cash as i64 - before_cash[o] as i64;
                                if got < d.amount as i64 {
                                    failures.push(format!(
                                        "seed {seed} step {guard}: debt ${} (seat {} -> seat {}) resolved but creditor gained only ${got} - {:?}\n  new log: {:?}",
                                        d.amount, d.p, o, d, &new_lines));
                                }
                            }
                            None => {
                                let pot_collected = new_lines.iter().any(|l| l.contains("FREE PARKING POT"));
                                let pot_gain = g.pot as i64 - before_pot as i64;
                                if !pot_collected && pot_gain < d.amount as i64 {
                                    failures.push(format!(
                                        "seed {seed} step {guard}: bank debt ${} ({}) resolved but pot gained only ${pot_gain} - {:?}\n  new log: {:?}",
                                        d.amount, d.why, d, &new_lines));
                                }
                            }
                        }
                    }
                }
            }
            // (c) every "$" log line must account for the total's change
            let mut expected = 0i64;
            let mut skip = false;
            let mut unknown = None;
            for l in &new_lines {
                if l.contains("IS BANKRUPT") { skip = true; continue; }
                match line_delta(l) {
                    Some(v) => expected += v,
                    None => { unknown = Some(l.clone()); break; }
                }
            }
            if let Some(u) = unknown {
                failures.push(format!("seed {seed} step {guard}: unaccounted '$' log line: {u}"));
            } else if !skip {
                let actual = total(&g) - before_total;
                if actual != expected {
                    failures.push(format!(
                        "seed {seed} step {guard}: total money changed by {actual} but the log accounts for {expected}\n  new log: {:?}\n  debt now: {:?}",
                        &new_lines, g.debt));
                }
            }
            // (d) bankrupts are clean
            for (i, p) in g.players.iter().enumerate() {
                if !p.alive && (p.cash != 0 || (0..40).any(|s| g.owner[s] == Some(i))) {
                    failures.push(format!("seed {seed} step {guard}: bankrupt seat {i} kept cash {} or property", p.cash));
                }
            }
            if failures.len() > 12 { break; } // keep the report readable
        }
        if g.phase != Phase::GameOver && failures.is_empty() {
            // no money failures but the game never finished: a real stall
            failures.push(format!(
                "seed {seed}: game stalled (guard={guard}, phase {:?})\nlast log: {:?}",
                g.phase, &g.log[g.log.len().saturating_sub(6)..]));
            break; // a stall is a hard bug - stop the audit here
        }
    }
    assert!(failures.is_empty(), "money audit failures:\n{}", failures.join("\n"));
}
