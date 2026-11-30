//! Where the cards go, as pure functions (docs/plan-notifications.md section 6; decisions M2, M3, M11, M16).
//!
//! * The slot: bottom-right, just above the panel near the bell: the bottom card's bottom edge is `PanelHeight` +
//!   `PanelGap` (notify.conf `[Cards]`, default 40 + 12) above the screen's bottom edge, `RightMargin` from the right.
//! * A stack of up to `MaxCards` (3) growing upward, `Spacing` apart; fewer when the output is too short for them
//!   (`capacity`). Everything is in the output's logical pixels (layer-shell margins are logical), so a 2x output of
//!   1280 x 720 pixels is a 640 x 360 one here.
//! * Which notifications get a card (`plan`): a card that shows stays until it goes (it is never pushed off by a
//!   newer normal one; only a critical one arriving at a full stack sends the normal card shown last back to waiting,
//!   since S4); free slots are filled critical first, then oldest first (FIFO), so a burst shows its first ones and
//!   the rest wait unseen (KDE's over-the-limit rows, research 4.2). Waiting ones are counted as "+N" on the top card.
//! * While a history panel is open on the cards' output, every card moves left by its width (`history_offset`).
//! * Order on screen (M16, like ME1, not KDE): critical ones nearest the panel, then the newest CARD nearest the panel
//!   (the one that became a card last), each new card pushing the older ones up.
//! * Fullscreen (the task's rule for S3): on an output with a fullscreen window only critical cards show; the others
//!   wait (their safety timer runs) until it is gone.
//! * The moves between slots glide on the KWin slide spring (`Glide`, `normandy_common::spring::push`).

use normandy_common::spring;

use crate::card::CARD_MIN_H;
use crate::settings::CardSettings;

/// One live notification as the planner sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Candidate {
    pub id: u32,
    pub critical: bool,
    /// Arrival order (the store's creation time): oldest first.
    pub arrived: u64,
    /// Some(seq) when a card already shows it: the order it became a card (higher = later).
    pub card_seq: Option<u64>,
}

/// The planner's answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// (id, card seq) per slot, slot 0 nearest the panel. New cards get seqs from `next_seq` upward.
    pub slots: Vec<(u32, u64)>,
    /// How many live notifications have no card ("+N" on the top card, M11).
    pub waiting: u32,
}

/// How many cards fit on an output `output_h` logical pixels high: at most `MaxCards`, at least 1. Cards differ in
/// height, so the plan uses the art's minimum height; a taller one may make the top card's slot exceed the output.
pub fn capacity(c: &CardSettings, output_h: i32) -> usize {
    let pitch = CARD_MIN_H as i32 + c.spacing;
    let room = output_h - c.panel_height - c.panel_gap + c.spacing;
    let fits = if pitch > 0 { (room / pitch).max(0) as usize } else { c.max_cards };
    fits.clamp(1, c.max_cards.max(1))
}

/// The bottom margin of each slot (0 = nearest the panel), from the cards' heights: slot 0 sits at `PanelHeight` +
/// `PanelGap`, and each next slot is the previous card's height plus KDE's `popupSpacing` (`Spacing`) higher.
pub fn slot_bottoms(c: &CardSettings, heights: &[i32]) -> Vec<i32> {
    let mut bottoms = Vec::with_capacity(heights.len());
    let mut bottom = c.panel_height + c.panel_gap;
    for h in heights {
        bottoms.push(bottom);
        bottom += (*h).max(1) + c.spacing;
    }
    bottoms
}

/// The bottom margin of slot `slot` when every card has the art's minimum height (the old fixed-size rule).
pub fn slot_bottom(c: &CardSettings, slot: usize) -> i32 {
    slot_bottoms(c, &vec![CARD_MIN_H as i32; slot + 1])[slot]
}

/// Which notifications get a card and in which slot. `fullscreen` = the cards' output has a fullscreen window.
pub fn plan(cands: &[Candidate], capacity: usize, fullscreen: bool, next_seq: u64) -> Plan {
    let eligible: Vec<&Candidate> = cands.iter().filter(|c| !fullscreen || c.critical).collect();
    // Cards that show keep their place (critical first, then the longest shown), as far as there is room.
    let mut keep: Vec<(&Candidate, u64)> = eligible.iter().filter_map(|c| c.card_seq.map(|s| (*c, s))).collect();
    keep.sort_by_key(|(c, s)| (!c.critical, *s));
    keep.truncate(capacity);
    // research 3.4: KDE's popup model sorts critical ones first, so a waiting critical one takes a slot even when the
    // stack is full: the normal card shown last goes back to waiting (it comes back later with its full timeout).
    let critical_waiting = eligible.iter().filter(|c| c.critical && c.card_seq.is_none()).count();
    let mut need = critical_waiting.saturating_sub(capacity.saturating_sub(keep.len()));
    while need > 0 {
        let Some(pos) = keep.iter().rposition(|(c, _)| !c.critical) else { break };
        keep.remove(pos);
        need -= 1;
    }
    // Free slots: critical first, then the oldest waiting.
    let mut waiting: Vec<&Candidate> = eligible.iter().filter(|c| c.card_seq.is_none()).copied().collect();
    waiting.sort_by_key(|c| (!c.critical, c.arrived, c.id));
    let free = capacity.saturating_sub(keep.len());
    for (k, c) in waiting.into_iter().take(free).enumerate() {
        keep.push((c, next_seq + k as u64));
    }
    // On screen: critical nearest the panel, then the newest card.
    keep.sort_by_key(|(c, s)| (!c.critical, std::cmp::Reverse(*s)));
    let slots: Vec<(u32, u64)> = keep.iter().map(|(c, s)| (c.id, *s)).collect();
    Plan { waiting: (cands.len() - slots.len()) as u32, slots }
}

/// The extra right margin of every card while a history panel is open (plan section 6, research 4.2: the popups
/// stay and move out of its way): its width plus `Spacing` when it is on the cards' output, else 0. `panel` is the
/// `HistoryPanel` report (output connector, width); an empty output there means "the frontend's choice", taken as
/// the cards' output.
pub fn history_offset(c: &CardSettings, panel: Option<&(String, i32)>, cards_output: &str) -> i32 {
    match panel {
        Some((output, width)) if *width > 0 && (output.is_empty() || output == cards_output) => width + c.spacing,
        _ => 0,
    }
}

/// A move from one bottom margin to another on the KWin slide spring (`spring::push`): older cards glide up when a
/// new one arrives and down when one leaves (M1, M16). Times in ms.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glide {
    from: f64,
    to: f64,
    start: u64,
}

impl Glide {
    /// At rest at `to`.
    pub fn at(to: f64) -> Self {
        Self { from: to, to, start: 0 }
    }

    pub fn target(&self) -> f64 {
        self.to
    }

    /// Where it is at `now`, at KDE's animation `factor` (0 = already there).
    pub fn value(&self, now: u64, factor: f64) -> f64 {
        let t = now.saturating_sub(self.start) as f64 / 1000.0;
        self.from + (self.to - self.from) * spring::push(t, factor)
    }

    /// A new target: the move starts from where it is now, so a move can be redirected without a jump.
    pub fn retarget(&mut self, now: u64, to: f64, factor: f64) {
        if to != self.to {
            self.from = self.value(now, factor);
            self.to = to;
            self.start = now;
        }
    }

    /// Within half a pixel of the target.
    pub fn settled(&self, now: u64, factor: f64) -> bool {
        (self.value(now, factor) - self.to).abs() < spring::EPS_PX
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conf() -> CardSettings {
        CardSettings::default()
    }

    fn cand(id: u32, arrived: u64) -> Candidate {
        Candidate { id, critical: false, arrived, card_seq: None }
    }

    fn ids(p: &Plan) -> Vec<u32> {
        p.slots.iter().map(|(id, _)| *id).collect()
    }

    #[test]
    fn slots_sit_above_the_panel_and_grow_upward_by_each_cards_height() {
        // M2: 40 px panel + 12 px gap; the pitch is the card below's height plus Spacing (8)
        let c = conf();
        assert_eq!(slot_bottoms(&c, &[100, 150, 120]), vec![52, 160, 318]);
        assert_eq!((slot_bottom(&c, 0), slot_bottom(&c, 1), slot_bottom(&c, 2)), (52, 134, 216), "the art's 74 px minimum");
        let tall = CardSettings { panel_height: 48, panel_gap: 4, spacing: 0, ..conf() };
        assert_eq!(slot_bottoms(&tall, &[100, 100, 100]), vec![52, 152, 252], "from notify.conf, nothing hardcoded");
    }

    #[test]
    fn one_two_three_cards_newest_nearest_the_panel() {
        let c = conf();
        let cap = capacity(&c, 1080);
        assert_eq!(cap, 3);
        let one = plan(&[cand(1, 10)], cap, false, 0);
        assert_eq!((ids(&one), one.waiting), (vec![1], 0));
        // 2 arrives while 1 shows: 2 takes slot 0 (nearest the panel), 1 is pushed up to slot 1 (M16)
        let shown1 = Candidate { card_seq: Some(0), ..cand(1, 10) };
        let two = plan(&[shown1, cand(2, 20)], cap, false, 1);
        assert_eq!(ids(&two), vec![2, 1]);
        assert_eq!(two.slots[0], (2, 1));
        let shown2 = Candidate { card_seq: Some(1), ..cand(2, 20) };
        let three = plan(&[shown1, shown2, cand(3, 30)], cap, false, 2);
        assert_eq!((ids(&three), three.waiting), (vec![3, 2, 1], 0));
    }

    #[test]
    fn a_burst_of_five_shows_the_first_three_and_counts_two() {
        // M3, M11: three cards, "+2" on the top one; the first ones show (FIFO), the newest of them nearest the panel
        let burst: Vec<Candidate> = (1..=5).map(|i| cand(i, i as u64 * 10)).collect();
        let p = plan(&burst, 3, false, 0);
        assert_eq!((ids(&p), p.waiting), (vec![3, 2, 1], 2));
        // a card leaves (1 timed out): the oldest waiting one (4) shows, as the newest card, nearest the panel
        let now: Vec<Candidate> = vec![
            Candidate { card_seq: Some(1), ..cand(2, 20) },
            Candidate { card_seq: Some(2), ..cand(3, 30) },
            cand(4, 40),
            cand(5, 50),
        ];
        let p = plan(&now, 3, false, 3);
        assert_eq!((ids(&p), p.waiting), (vec![4, 3, 2], 1));
        // a shown card is never pushed off by a newer one
        let full: Vec<Candidate> = (1..=3).map(|i| Candidate { card_seq: Some(i as u64), ..cand(i, i as u64) }).chain([cand(9, 99)]).collect();
        assert_eq!(ids(&plan(&full, 3, false, 4)), vec![3, 2, 1]);
    }

    #[test]
    fn critical_goes_first_and_nearest_the_panel() {
        let crit = Candidate { critical: true, ..cand(7, 70) };
        let p = plan(&[cand(1, 10), cand(2, 20), cand(3, 30), crit], 3, false, 0);
        assert_eq!((ids(&p), p.waiting), (vec![7, 2, 1], 1), "critical jumps the queue, the newest normal one waits");
        assert_eq!(p.slots[0].0, 7);
    }

    #[test]
    fn a_critical_one_takes_a_slot_from_a_full_stack() {
        // research 3.4: critical first. Three normal cards show; a critical one arrives: the normal card shown last
        // (3) goes back to waiting, the critical one sits nearest the panel.
        let shown: Vec<Candidate> = (1..=3).map(|i| Candidate { card_seq: Some(i as u64), ..cand(i, i as u64) }).collect();
        let crit = Candidate { critical: true, ..cand(7, 70) };
        let p = plan(&[shown[0], shown[1], shown[2], crit], 3, false, 4);
        assert_eq!((ids(&p), p.waiting), (vec![7, 2, 1], 1));
        // a full stack of critical ones is never broken up
        let crits: Vec<Candidate> = (1..=3).map(|i| Candidate { critical: true, card_seq: Some(i as u64), ..cand(i, i as u64) }).collect();
        let p = plan(&[crits[0], crits[1], crits[2], crit], 3, false, 4);
        assert_eq!((ids(&p), p.waiting), (vec![3, 2, 1], 1));
    }

    #[test]
    fn the_cards_move_out_of_the_history_panels_way() {
        let c = conf();
        let panel = ("eDP-1".to_string(), 306);
        assert_eq!(history_offset(&c, Some(&panel), "eDP-1"), 306 + 8, "its width plus Spacing");
        assert_eq!(history_offset(&c, Some(&panel), "HDMI-A-1"), 0, "another output: nothing moves");
        assert_eq!(history_offset(&c, None, "eDP-1"), 0);
        assert_eq!(history_offset(&c, Some(&(String::new(), 306)), "eDP-1"), 314, "no output named: ours");
        assert_eq!(history_offset(&c, Some(&("eDP-1".into(), 0)), "eDP-1"), 0, "width 0 = closed");
    }

    #[test]
    fn fullscreen_output_shows_only_critical() {
        let crit = Candidate { critical: true, ..cand(7, 70) };
        let shown = Candidate { card_seq: Some(0), ..cand(1, 10) };
        let p = plan(&[shown, cand(2, 20), crit], 3, true, 1);
        assert_eq!((ids(&p), p.waiting), (vec![7], 2), "the shown normal card is taken off; it waits with the other");
    }

    #[test]
    fn outputs_of_different_sizes_and_scales_fit_fewer_cards() {
        // logical heights: 1080p at 1x; 1440p at 1.5x = 960; 1280 x 720 at 2x = 360; a tiny 200
        let c = conf();
        assert_eq!(capacity(&c, 1080), 3);
        assert_eq!(capacity(&c, 960), 3);
        assert_eq!(capacity(&c, 360), 3, "52 + 74 + 8 + 74 = 208; the art's minimum height fits three");
        assert_eq!(capacity(&c, 200), 1);
        assert_eq!(capacity(&c, 10), 1, "at least one, even if it does not fit");
        let five = CardSettings { max_cards: 5, ..conf() };
        assert_eq!(capacity(&five, 2160), 5);
        assert_eq!(capacity(&five, 500), 5);
        let p = plan(&(1..=4).map(|i| cand(i, i as u64)).collect::<Vec<_>>(), capacity(&c, 200), false, 0);
        assert_eq!((ids(&p), p.waiting), (vec![1], 3));
    }

    #[test]
    fn the_push_glides_the_older_cards_up_one_pitch() {
        let c = conf();
        // card 1 rests in slot 0; card 2 (100 px high) arrives: card 1's target becomes slot 1
        let mut g = Glide::at(slot_bottom(&c, 0) as f64);
        g.retarget(1000, slot_bottoms(&c, &[100, 100])[1] as f64, 1.0);
        assert_eq!(g.target(), 160.0);
        assert_eq!(g.value(1000, 1.0), 52.0, "it starts where it was");
        let mid = g.value(1100, 1.0);
        assert!(mid > 52.0 && mid < 160.0);
        assert!(g.settled(1300, 1.0), "0.3 s: the push is done (spring::PUSH_S)");
        // redirected mid-way (a card below left): no jump
        let mut h = g;
        h.retarget(1100, 52.0, 1.0);
        assert!((h.value(1100, 1.0) - mid).abs() < 1e-9);
        // animations off: at the target at once
        let mut z = Glide::at(52.0);
        z.retarget(5, 160.0, 0.0);
        assert_eq!(z.value(5, 0.0), 160.0);
        // the same target again does not restart the move
        let mut s = Glide::at(52.0);
        s.retarget(0, 160.0, 1.0);
        s.retarget(150, 160.0, 1.0);
        assert!(s.settled(300, 1.0));
    }
}
