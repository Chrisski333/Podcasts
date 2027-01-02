//! Release rhythm of a podcast (since 3.5.5): when the next episode can be expected - worked out from the dates of its episodes, shown
//! on the podcast page and used to update the podcast more often around that time (and less often while it rests, see updater.rs).
//!
//! The rule above everything else: no rhythm is made up. A podcast only gets one if its recent episodes really follow it; everything
//! else is 'irregular' (or 'unknown' with too few episodes), and then nothing is predicted.
//!
//! 1. Release events: the publication times of the episodes without trailers and bonus episodes, at most three years back, episodes
//!    within 12 hours of each other count as one release (a double episode is not a rhythm of its own). Fewer than 5 events: 'unknown'.
//! 2. Seasons: the events are split into runs at long breaks - a gap of at least 21 days that is also at least three times the typical
//!    gap (the median of all gaps), or a change of the season number (<itunes:season> / <podcast:season>) with a gap of at least 14 days
//!    and twice the typical gap. So a podcast that publishes weekly for three months, rests for half a year and comes back with a new
//!    season is seen as two weekly runs with a break - not as an irregular podcast, and not as one with a rhythm of half a year.
//! 3. Pattern of a run (only its last 30 events, so a podcast that changed its rhythm is judged by the new one; at least 5 events):
//!    - daily: gaps of about one day (80 % of them between 12 and 36 hours)
//!    - weekdays: 95 % of the events on Monday to Friday, 85 % of the gaps one day or a weekend
//!    - weekly on 1 to 3 weekdays: the smallest set of weekdays with 85 % of the events, and these days are really used: at least 75 % of
//!      all weeks of the run have their releases on them (a few skipped weeks are fine, a podcast that only sometimes publishes is not)
//!    - every two weeks on one weekday: the same, counted over every second week (and 85 % of the events in the same week parity)
//!    - monthly: 75 % of the gaps between 24 and 38 days (anchored on the usual day of the month if 70 % are within 3 days of it)
//!
//!    The usual hour is given only if 70 % of the releases are within two hours of it.
//! 4. The state:
//!    - active: the current run has a pattern - the next release is the next slot of it after the last episode.
//!    - due: that slot has passed a short while ago (up to half a period, at least a day) without an episode: it is shown as due. Later
//!      the next slot after now is shown (a single missing episode does not end a rhythm) ...
//!    - pause: ... unless the podcast is overdue by more than two periods and at least 14 days: then it rests (a season break or an end);
//!      nothing is predicted, the page says since when, and with the lengths of earlier breaks if it had any (facts, no forecast).
//!    - new_season: the current run is too short for a pattern of its own (a new season has just begun after a break - even with a single
//!      episode), but the run right before the break had one and the new episodes do not contradict it (their gaps between half and twice
//!      the period): that rhythm is assumed for the new season.
//!    - irregular / unknown: no pattern - no prediction (the page only says when the last episode came).
//!
//! 5. The schedule the podcast declares (since 3.5.6, <podcast:updateFrequency>, see analyze_with): it comes first when the app
//!    understands its rule (daily, weekdays, weekly, every two weeks, monthly, with an end) and the episodes do not clearly contradict it;
//!    the own analysis is the check (overdue = 'pause', another rhythm = the own one stays). A finished podcast ('complete') and a plan
//!    that has ended ('ended', e.g. the end of a season) get no next episode.
//!
//! Times: weekdays and hours are those of the local time zone of the device (a podcast published 'on Wednesday at 6' means that here).

use crate::core::{Core, now_ms};
use anyhow::Result;
use chrono::{Datelike, Months, NaiveDate, TimeZone, Timelike};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

const DAY: i64 = 86_400_000;

/// Result of the analysis (stored in shows.rhythm as JSON, sent to the UI as it is)
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
pub struct Rhythm {
    /// 'unknown' (too few episodes), 'irregular', 'daily', 'weekdays', 'weekly', 'biweekly', 'monthly'
    pub kind: String,
    /// weekly / biweekly: the weekdays (0 = Monday .. 6 = Sunday)
    pub days: Vec<u32>,
    /// monthly: the usual day of the month (0 = none)
    pub dom: u32,
    /// the usual local hour of the releases, if there is one
    pub hour: Option<u32>,
    /// 'active', 'due', 'pause', 'new_season' or '' (no pattern); since 3.5.6 also 'complete' (the podcast is finished) and 'ended' (its
    /// declared plan has ended), see analyze_with
    pub state: String,
    /// expected next release (ms; at the usual hour, else at noon of that day), 0 = none
    pub next: i64,
    /// the last release (ms)
    pub last: i64,
    /// lengths of the earlier breaks between seasons in days (newest first, at most 3)
    pub breaks: Vec<i64>,
    /// typical length of the period in days (for the refresh windows)
    pub period: f64,
    /// when it was worked out (ms)
    pub at: i64,
    /// since 3.5.6: 'feed' if the schedule the podcast declares gives kind, days and next episode ('' = the own analysis), the text of
    /// that schedule ('' = none) and the end of the declared plan (ms, 0 = open; see analyze_with)
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub until: i64,
}

/// A pattern found in a run of releases
#[derive(Clone, Debug, PartialEq)]
struct Pattern {
    kind: &'static str,
    days: Vec<u32>,
    dom: u32,
    hour: Option<u32>,
    /// biweekly: the parity of the weeks with releases
    parity: i64,
    period: f64,
}

fn median(v: &[f64]) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    let n = s.len();
    if n % 2 == 1 { s[n / 2] } else { (s[n / 2 - 1] + s[n / 2]) / 2.0 }
}

fn share(v: &[f64], f: impl Fn(f64) -> bool) -> f64 {
    if v.is_empty() { 0.0 } else { v.iter().filter(|x| f(**x)).count() as f64 / v.len() as f64 }
}

/// Monday-based number of the week of a date
fn week_of(d: NaiveDate) -> i64 {
    (d.num_days_from_ce() as i64 - 1).div_euclid(7)
}

/// The usual hour: the median hour if 70 % of the releases are within two hours of it (on the clock face)
fn usual_hour(hours: &[u32]) -> Option<u32> {
    if hours.len() < 4 {
        return None;
    }
    // (the hour with the most releases within two hours, which also copes with releases around midnight)
    let near = |a: u32, b: u32| {
        let d = (a as i32 - b as i32).rem_euclid(24);
        d.min(24 - d) <= 2
    };
    let (best, cnt) = (0..24u32).map(|h| (h, hours.iter().filter(|x| near(**x, h)).count())).max_by_key(|x| x.1)?;
    if cnt as f64 / hours.len() as f64 >= 0.7 {
        // (the exact hour: the most frequent one near the best)
        (0..24u32).filter(|h| near(*h, best)).max_by_key(|h| hours.iter().filter(|x| *x == h).count())
    } else {
        None
    }
}

/// The pattern of a run of release times (ms, ascending; at least 5), or None if it has none
fn classify<Tz: TimeZone>(run: &[i64], tz: &Tz) -> Option<Pattern> {
    let run = &run[run.len().saturating_sub(30)..];
    if run.len() < 5 {
        return None;
    }
    let local: Vec<_> = run.iter().filter_map(|t| tz.timestamp_millis_opt(*t).single()).collect();
    if local.len() != run.len() {
        return None;
    }
    let gaps: Vec<f64> = run.windows(2).map(|w| (w[1] - w[0]) as f64 / DAY as f64).collect();
    let dates: Vec<NaiveDate> = local.iter().map(|d| d.date_naive()).collect();
    let wds: Vec<u32> = dates.iter().map(|d| d.weekday().num_days_from_monday()).collect();
    let hour = usual_hour(&local.iter().map(|d| d.hour()).collect::<Vec<_>>());
    let med = median(&gaps);
    let n = run.len() as f64;
    let base = |kind: &'static str, period: f64| Pattern { kind, days: vec![], dom: 0, hour, parity: 0, period };

    // daily and weekdays
    if med <= 1.5 {
        let on_weekdays = wds.iter().filter(|d| **d < 5).count() as f64 / n;
        if on_weekdays >= 0.95 && run.len() >= 8 {
            let fits = gaps.iter().zip(wds.iter()).filter(|(g, wd)| (0.5..=1.5).contains(*g) || (**wd == 4 && (2.5..=3.5).contains(*g))).count();
            if fits as f64 / gaps.len() as f64 >= 0.85 {
                return Some(base("weekdays", 7.0 / 5.0));
            }
        }
        if share(&gaps, |g| (0.5..=1.5).contains(&g)) >= 0.8 {
            return Some(base("daily", 1.0));
        }
        return None;
    }

    // weekly on a few weekdays: the smallest set of weekdays with 85 % of the releases
    let mut counts = [0usize; 7];
    for d in &wds {
        counts[*d as usize] += 1;
    }
    let mut order: Vec<u32> = (0..7).collect();
    order.sort_by_key(|d| std::cmp::Reverse(counts[*d as usize]));
    let (w0, w1) = (week_of(dates[0]), week_of(*dates.last()?));
    let weeks = (w1 - w0 + 1) as f64;
    for k in 1..=3usize {
        let set: Vec<u32> = order[..k].to_vec();
        let covered = set.iter().map(|d| counts[*d as usize]).sum::<usize>() as f64 / n;
        if covered < 0.85 {
            continue;
        }
        // (distinct (week, weekday) slots that were used)
        let mut slots: Vec<(i64, u32)> = dates.iter().zip(wds.iter()).filter(|(_, wd)| set.contains(wd)).map(|(d, wd)| (week_of(*d), *wd)).collect();
        slots.sort();
        slots.dedup();
        let mut days = set.clone();
        days.sort();
        // every week
        if slots.len() as f64 / (weeks * k as f64) >= 0.75 && med <= 7.0 * 1.3 {
            return Some(Pattern { days, ..base("weekly", 7.0 / k as f64) });
        }
        // every second week (one weekday)
        if k == 1 {
            let par0 = slots.iter().filter(|(w, _)| w.rem_euclid(2) == 0).count();
            let parity = if par0 * 2 >= slots.len() { 0 } else { 1 };
            let same = slots.iter().filter(|(w, _)| w.rem_euclid(2) == parity).count() as f64;
            if same / slots.len() as f64 >= 0.85 && same / (weeks / 2.0).max(1.0) >= 0.75 && (10.0..=18.0).contains(&med) {
                return Some(Pattern { days, parity, ..base("biweekly", 14.0) });
            }
        }
        break;
    }

    // monthly
    if (24.0..=38.0).contains(&med) && share(&gaps, |g| (24.0..=38.0).contains(&g)) >= 0.75 {
        let doms: Vec<f64> = dates.iter().map(|d| d.day() as f64).collect();
        let m = median(&doms);
        let dom = if share(&doms, |d| (d - m).abs() <= 3.0) >= 0.7 { m.round() as u32 } else { 0 };
        return Some(Pattern { dom, ..base("monthly", 30.44) });
    }
    None
}

/// Time (ms) of a local date at the usual hour (or noon)
fn at_hour<Tz: TimeZone>(d: NaiveDate, hour: Option<u32>, tz: &Tz) -> Option<i64> {
    let dt = d.and_hms_opt(hour.unwrap_or(12), 0, 0)?;
    tz.from_local_datetime(&dt).earliest().map(|x| x.timestamp_millis())
}

/// The first slot of a pattern on a date after `after` (a local date)
fn slot_after<Tz: TimeZone>(p: &Pattern, after: NaiveDate, tz: &Tz) -> Option<i64> {
    let day = match p.kind {
        "monthly" => {
            let next = after.checked_add_months(Months::new(1))?;
            if p.dom > 0 {
                // (the usual day of the month in the month after `after`, or in its month if that day is still to come)
                let in_month = |y: i32, m: u32| (0..4).find_map(|k| NaiveDate::from_ymd_opt(y, m, p.dom - k.min(p.dom - 1)));
                // (not within 10 days of the last release: one a day early belongs to this month already)
                let this = in_month(after.year(), after.month()).filter(|d| (*d - after).num_days() >= 10);
                this.or_else(|| in_month(next.year(), next.month()))?
            } else {
                next
            }
        }
        _ => {
            let mut d = after.succ_opt()?;
            let mut found = None;
            for _ in 0..30 {
                let wd = d.weekday().num_days_from_monday();
                let ok = match p.kind {
                    "daily" => true,
                    "weekdays" => wd < 5,
                    "weekly" => p.days.contains(&wd),
                    "biweekly" => p.days.contains(&wd) && week_of(d).rem_euclid(2) == p.parity,
                    _ => false,
                };
                if ok {
                    found = Some(d);
                    break;
                }
                d = d.succ_opt()?;
            }
            found?
        }
    };
    at_hour(day, p.hour, tz)
}

/// Works out the rhythm of a podcast from its episodes: (publication time in ms, season number, kind of episode)
pub fn analyze<Tz: TimeZone>(eps: &[(i64, Option<i64>, String)], now: i64, tz: &Tz) -> Rhythm {
    let mut list: Vec<(i64, Option<i64>)> = eps
        .iter()
        .filter(|(t, _, ty)| *t > 0 && *t <= now + DAY && *t >= now - 3 * 365 * DAY && ty != "trailer" && ty != "bonus")
        .map(|(t, s, _)| (*t, *s))
        .collect();
    list.sort();
    // (releases within 12 hours count as one)
    let mut ev: Vec<(i64, Option<i64>)> = vec![];
    for e in list {
        if ev.last().is_none_or(|l| e.0 - l.0 >= DAY / 2) {
            ev.push(e);
        }
    }
    let mut r = Rhythm { at: now, last: ev.last().map(|e| e.0).unwrap_or(0), ..Default::default() };
    if ev.len() < 5 {
        r.kind = "unknown".into();
        return r;
    }
    // runs between season breaks
    let gaps: Vec<f64> = ev.windows(2).map(|w| (w[1].0 - w[0].0) as f64 / DAY as f64).collect();
    let med = median(&gaps);
    let mut runs: Vec<Vec<i64>> = vec![vec![ev[0].0]];
    let mut breaks = vec![];
    for (k, g) in gaps.iter().enumerate() {
        let season_change = matches!((ev[k].1, ev[k + 1].1), (Some(a), Some(b)) if a != b);
        if (*g >= 21.0 && *g >= 3.0 * med) || (season_change && *g >= 14.0 && *g >= 2.0 * med) {
            breaks.push(g.round() as i64);
            runs.push(vec![]);
        }
        runs.last_mut().unwrap().push(ev[k + 1].0);
    }
    breaks.reverse();
    breaks.truncate(3);
    r.breaks = breaks;
    let cur = runs.last().cloned().unwrap_or_default();
    let mut pattern = classify(&cur, tz);
    let mut state = "active";
    if pattern.is_none() && cur.len() < 5 && runs.len() > 1 {
        // a new season that has just begun: the rhythm of the season before - only the one right before it (a short, patternless run in
        // between means the podcast has changed) - if the new episodes fit it
        if let Some(mut p) = classify(&runs[runs.len() - 2], tz) {
            // (every second week: the new season may have moved by a week - its own weeks count)
            if p.kind == "biweekly"
                && let Some(d) = cur.last().and_then(|t| tz.timestamp_millis_opt(*t).single())
            {
                p.parity = week_of(d.date_naive()).rem_euclid(2);
            }
            let fits = cur.windows(2).all(|w| {
                let g = (w[1] - w[0]) as f64 / DAY as f64;
                g >= p.period * 0.5 && g <= p.period * 2.0 + 1.0
            });
            if fits {
                pattern = Some(p);
                state = "new_season";
            }
        }
    }
    let Some(p) = pattern else {
        r.kind = "irregular".into();
        return r;
    };
    r.kind = p.kind.into();
    r.days = p.days.clone();
    r.dom = p.dom;
    r.hour = p.hour;
    r.period = p.period;
    let Some(last_local) = tz.timestamp_millis_opt(r.last).single() else {
        r.kind = "irregular".into();
        return r;
    };
    let (st, next) = place_next(&p, last_local.date_naive(), now, tz, state);
    r.state = st.into();
    r.next = next;
    r
}

/// The next release of a pattern after the last one (a local date) and the state: `state` if it is still to come; 'due' if it passed a
/// short while ago (up to half a period, at least a day); later the next slot after now - or 'pause' (next 0) if the podcast is overdue
/// by more than twice the period (at least two weeks).
fn place_next<Tz: TimeZone>(p: &Pattern, last: NaiveDate, now: i64, tz: &Tz, state: &'static str) -> (&'static str, i64) {
    let mut next = slot_after(p, last, tz).unwrap_or(0);
    let grace = (p.period * 0.5).max(1.0) * DAY as f64;
    if next > 0 && now > next && (now as f64) <= next as f64 + grace {
        return ("due", next);
    }
    if next > 0 && (now as f64) > next as f64 + grace {
        let overdue = (now - next) as f64 / DAY as f64;
        if overdue > (2.0 * p.period).max(14.0) {
            return ("pause", 0);
        }
        if let Some(today) = tz.timestamp_millis_opt(now).single() {
            next = today.date_naive().pred_opt().and_then(|d| slot_after(p, d, tz)).unwrap_or(0);
            if next > 0 && next < now - DAY / 2 {
                next = slot_after(p, today.date_naive(), tz).unwrap_or(0);
            }
        }
    }
    (state, next)
}

/* ---- The schedule a podcast declares (since 3.5.6, <podcast:updateFrequency>) ---- */

/// The declared rule as a pattern, with the end of the plan (ms, 0 = open) - None for rules the app does not understand (every year,
/// 'the first Monday of the month', every three weeks, ...): then only the text of the feed is shown, and the own analysis stays.
/// Understood: FREQ=DAILY (BYDAY=MO,TU,WE,TH,FR = weekdays, other days = weekly on them), FREQ=WEEKLY with INTERVAL 1 or 2 (the days from
/// BYDAY, else the weekday of DTSTART, else that of the last episode), FREQ=MONTHLY (BYMONTHDAY, else the day of DTSTART), BYHOUR, UNTIL
/// and COUNT (the end of COUNT releases from DTSTART). The hour: BYHOUR, else that of DTSTART unless it is midnight UTC (a date without a
/// time), else the usual hour found in the episodes.
fn declared_pattern<Tz: TimeZone>(u: &crate::feedparse::UpdateFreq, last: i64, own_hour: Option<u32>, tz: &Tz) -> Option<(Pattern, i64)> {
    let mut freq = "";
    let (mut interval, mut count) = (1u32, 0u32);
    let (mut days, mut dom, mut hour, mut until) = (Vec::<u32>::new(), 0u32, None::<u32>, 0i64);
    for part in u.rrule.split(';') {
        let Some((k, v)) = part.split_once('=') else { continue };
        match k.trim() {
            "FREQ" => freq = v.trim(),
            "INTERVAL" => interval = v.trim().parse().ok()?,
            "COUNT" => count = v.trim().parse().ok()?,
            "BYHOUR" => hour = v.trim().parse().ok().filter(|h| *h < 24),
            "BYMONTHDAY" => dom = v.trim().parse().ok().filter(|d| (1..=31).contains(d))?,
            "BYDAY" => {
                for d in v.split(',') {
                    // (a number before the day - '1MO', the first Monday - is not understood)
                    let wd = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"].iter().position(|x| *x == d.trim())? as u32;
                    if !days.contains(&wd) {
                        days.push(wd);
                    }
                }
            }
            "UNTIL" => {
                let v = v.trim();
                let date = NaiveDate::parse_from_str(v.get(..8)?, "%Y%m%d").ok()?;
                until = chrono::Utc.from_utc_datetime(&date.and_hms_opt(23, 59, 59)?).timestamp_millis();
            }
            _ => {}
        }
    }
    days.sort();
    let start = (u.dtstart > 0).then(|| tz.timestamp_millis_opt(u.dtstart).single()).flatten();
    if hour.is_none() && u.dtstart > 0 && u.dtstart % DAY != 0 {
        hour = start.as_ref().map(|d| d.hour());
    }
    let hour = hour.or(own_hour);
    let anchor = start.as_ref().map(|d| d.date_naive()).or_else(|| tz.timestamp_millis_opt(last).single().map(|d| d.date_naive()));
    let p = match (freq, interval) {
        ("DAILY", 1) if days.is_empty() || days.len() == 7 => Pattern { kind: "daily", days: vec![], dom: 0, hour, parity: 0, period: 1.0 },
        ("DAILY", 1) if days == [0, 1, 2, 3, 4] => Pattern { kind: "weekdays", days: vec![], dom: 0, hour, parity: 0, period: 7.0 / 5.0 },
        ("DAILY", 1) | ("WEEKLY", 1) | ("WEEKLY", 2) => {
            if days.is_empty() {
                days.push(anchor?.weekday().num_days_from_monday());
            }
            let n = days.len() as f64;
            if interval == 2 {
                Pattern { kind: "biweekly", parity: week_of(anchor?).rem_euclid(2), period: 14.0 / n, days, dom: 0, hour }
            } else {
                Pattern { kind: "weekly", period: 7.0 / n, days, dom: 0, hour, parity: 0 }
            }
        }
        ("MONTHLY", 1) if days.is_empty() => {
            let dom = if dom > 0 { dom } else { start.as_ref().map(|d| d.day()).unwrap_or(0) };
            Pattern { kind: "monthly", days: vec![], dom, hour, parity: 0, period: 30.44 }
        }
        _ => return None,
    };
    if until == 0 && count > 0 && u.dtstart > 0 {
        until = u.dtstart + ((count - 1) as f64 * p.period * DAY as f64) as i64 + DAY / 2;
    }
    Some((p, until))
}

/// The rhythm with the schedule the feed declares (since 3.5.6). The declared schedule comes first; the own analysis (see analyze) is the
/// check:
/// - complete="true": the podcast is finished - state 'complete', no next episode.
/// - a rule the app understands: its days and hour give the next episode. The plan has ended (UNTIL / COUNT passed): state 'ended' (e.g.
///   the end of a season). The podcast does not keep to the plan - overdue by more than twice the period (at least two weeks) - 'pause',
///   as with the own analysis. The episodes clearly follow another rhythm (own period more than 1.8 times longer or shorter): the own
///   analysis is kept, and the text of the feed is only shown beside it.
/// - anything else: the own analysis, with the text of the feed beside it.
pub fn analyze_with<Tz: TimeZone>(eps: &[(i64, Option<i64>, String)], declared: Option<&crate::feedparse::UpdateFreq>, now: i64, tz: &Tz) -> Rhythm {
    let mut r = analyze(eps, now, tz);
    let Some(u) = declared else { return r };
    r.label = u.label.clone();
    if u.complete {
        r.source = "feed".into();
        r.state = "complete".into();
        r.next = 0;
        return r;
    }
    let Some((p, until)) = declared_pattern(u, r.last, r.hour, tz) else { return r };
    let own_pattern = !matches!(r.kind.as_str(), "" | "unknown" | "irregular");
    if own_pattern && r.period > 0.0 && (r.period / p.period > 1.8 || p.period / r.period > 1.8) {
        return r;
    }
    r.source = "feed".into();
    r.kind = p.kind.into();
    r.days = p.days.clone();
    r.dom = p.dom;
    r.hour = p.hour;
    r.period = p.period;
    r.until = until;
    // (no episode yet: the first slot from today on)
    let last = tz.timestamp_millis_opt(if r.last > 0 { r.last } else { now - DAY }).single().map(|d| d.date_naive());
    let Some(last) = last else { return r };
    let state = if r.state == "new_season" { "new_season" } else { "active" };
    let (st, next) = if r.last > 0 { place_next(&p, last, now, tz, state) } else { (state, slot_after(&p, last, tz).unwrap_or(0)) };
    r.state = st.into();
    r.next = next;
    if until > 0 && (next == 0 || next > until) && until < now.max(next) {
        r.state = "ended".into();
        r.next = 0;
    }
    r
}

/// Works out and stores the rhythm of a podcast (after each update of its feed); returns it
pub async fn update(core: &Arc<Core>, show: i64) -> Result<Rhythm> {
    let eps = core
        .db
        .read(move |c| {
            let mut st = c.prepare("SELECT pub_date, season, ep_type FROM episodes WHERE show_id=? ORDER BY pub_date DESC LIMIT 400")?;
            let v = st
                .query_map([show], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?, r.get::<_, Option<String>>(2)?.unwrap_or_default())))?
                .filter_map(|x| x.ok())
                .collect::<Vec<_>>();
            let declared = crate::db::one::<String, _>(c, "SELECT update_freq FROM shows WHERE id=?", [show])?.unwrap_or_default();
            Ok((v, declared))
        })
        .await?;
    let (eps, declared) = eps;
    let declared = serde_json::from_str::<crate::feedparse::UpdateFreq>(&declared).ok();
    let r = analyze_with(&eps, declared.as_ref(), now_ms(), &chrono::Local);
    let text = serde_json::to_string(&r)?;
    core.db.write(move |c| crate::db::exec(c, "UPDATE shows SET rhythm=? WHERE id=?", rusqlite::params![text, show])).await?;
    Ok(r)
}

/// The stored rhythm of a podcast, worked out anew if it is older than an hour (the state depends on the time: due, late, resting)
pub async fn get(core: &Arc<Core>, show: i64) -> Result<Rhythm> {
    let text = core.db.read(move |c| crate::db::one::<String, _>(c, "SELECT rhythm FROM shows WHERE id=?", [show])).await?.unwrap_or_default();
    match serde_json::from_str::<Rhythm>(&text) {
        Ok(r) if now_ms() - r.at < 3_600_000 => Ok(r),
        _ => update(core, show).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    /// Releases at the dates (y, m, d) at 06:00 UTC
    fn at(dates: &[(i32, u32, u32)]) -> Vec<(i64, Option<i64>, String)> {
        dates.iter().map(|(y, m, d)| (Utc.with_ymd_and_hms(*y, *m, *d, 6, 0, 0).unwrap().timestamp_millis(), None, String::new())).collect()
    }
    fn ms(y: i32, m: u32, d: u32, h: u32) -> i64 {
        Utc.with_ymd_and_hms(y, m, d, h, 0, 0).unwrap().timestamp_millis()
    }
    /// Weekly on a weekday: n releases from a date on, every `step` days
    fn every(y: i32, m: u32, d: u32, step: i64, n: usize) -> Vec<(i64, Option<i64>, String)> {
        let start = ms(y, m, d, 6);
        (0..n).map(|k| (start + k as i64 * step * DAY, None, String::new())).collect()
    }

    #[test]
    fn weekly_with_a_skipped_week() {
        // Wednesdays from 2026-01-07, one week left out
        let mut eps = every(2026, 1, 7, 7, 12);
        eps.remove(5);
        let now = ms(2026, 3, 27, 12); // a Friday after the last one (2026-03-25)
        let r = analyze(&eps, now, &Utc);
        assert_eq!((r.kind.as_str(), r.days.clone(), r.hour, r.state.as_str()), ("weekly", vec![2], Some(6), "active"));
        assert_eq!(r.next, ms(2026, 4, 1, 6), "next Wednesday at six");
    }

    #[test]
    fn irregular_gets_no_rhythm() {
        // gaps of 2, 19, 5, 33, 8, 1, 46, 12 days
        let eps = at(&[(2026, 1, 1), (2026, 1, 3), (2026, 1, 22), (2026, 1, 27), (2026, 3, 1), (2026, 3, 9), (2026, 3, 10), (2026, 4, 25), (2026, 5, 7)]);
        let r = analyze(&eps, ms(2026, 5, 10, 12), &Utc);
        assert_eq!(r.kind, "irregular");
        assert_eq!((r.next, r.state.as_str()), (0, ""));
        // a podcast that publishes on all kinds of weekdays at roughly weekly gaps is not 'weekly' either
        let eps = at(&[(2026, 1, 5), (2026, 1, 14), (2026, 1, 18), (2026, 1, 29), (2026, 2, 3), (2026, 2, 14), (2026, 2, 19), (2026, 3, 4), (2026, 3, 8)]);
        assert_eq!(analyze(&eps, ms(2026, 3, 10, 12), &Utc).kind, "irregular");
        // too few episodes
        assert_eq!(analyze(&at(&[(2026, 1, 1), (2026, 1, 8), (2026, 1, 15)]), ms(2026, 1, 16, 0), &Utc).kind, "unknown");
    }

    #[test]
    fn seasons_with_breaks() {
        // season 1: 10 Mondays from 2025-01-06, then a break of about seven months, season 2: Mondays again from 2025-09-01 (8 weeks)
        let mut eps = every(2025, 1, 6, 7, 10);
        eps.extend(every(2025, 9, 1, 7, 8));
        // in the middle of season 2: weekly, next Monday
        let r = analyze(&eps, ms(2025, 10, 22, 12), &Utc);
        assert_eq!((r.kind.as_str(), r.days.clone(), r.state.as_str()), ("weekly", vec![0], "active"));
        assert_eq!(r.next, ms(2025, 10, 27, 6));
        assert_eq!(r.breaks, vec![175], "the break between the seasons, in days");
        // after the season: overdue by more than two weeks - a pause, nothing predicted
        let r = analyze(&eps, ms(2025, 11, 30, 12), &Utc);
        assert_eq!((r.kind.as_str(), r.state.as_str(), r.next), ("weekly", "pause", 0));
        // the Monday has passed two days ago: due
        let r = analyze(&eps, ms(2025, 10, 29, 12), &Utc);
        assert_eq!((r.state.as_str(), r.next), ("due", ms(2025, 10, 27, 6)));
        // one missed week only: still weekly, the next Monday after now
        let r = analyze(&eps, ms(2025, 11, 1, 12), &Utc);
        assert_eq!((r.state.as_str(), r.next), ("active", ms(2025, 11, 3, 6)));
        // season 3 has just begun with two episodes: the rhythm of season 2 is assumed
        let mut eps3 = eps.clone();
        eps3.extend(every(2026, 4, 6, 7, 2));
        let r = analyze(&eps3, ms(2026, 4, 14, 12), &Utc);
        assert_eq!((r.kind.as_str(), r.state.as_str(), r.next), ("weekly", "new_season", ms(2026, 4, 20, 6)));
        assert_eq!(r.breaks.len(), 2);
        // ... but not if its episodes contradict it (here: two days apart, then 40 days)
        let mut eps4 = eps.clone();
        eps4.extend(at(&[(2026, 4, 6), (2026, 4, 8), (2026, 5, 18)]));
        assert_eq!(analyze(&eps4, ms(2026, 5, 20, 12), &Utc).kind, "irregular");
    }

    #[test]
    fn season_numbers_split_runs() {
        // biweekly Thursdays; season 2 starts after a gap of four weeks (too short for a break by the gaps alone)
        let mut eps: Vec<_> = every(2026, 1, 1, 14, 6).into_iter().map(|(t, _, ty)| (t, Some(1), ty)).collect();
        let last = eps.last().unwrap().0;
        eps.extend((0..2).map(|k| (last + 28 * DAY + k * 14 * DAY, Some(2), String::new())));
        let r = analyze(&eps, last + 45 * DAY, &Utc);
        assert_eq!((r.kind.as_str(), r.state.as_str()), ("biweekly", "new_season"));
        assert_eq!(r.breaks, vec![28]);
    }

    #[test]
    fn other_patterns() {
        // Monday to Friday
        let mut eps = vec![];
        let mut d = NaiveDate::from_ymd_opt(2026, 2, 2).unwrap();
        while eps.len() < 20 {
            if d.weekday().num_days_from_monday() < 5 {
                eps.push((Utc.from_utc_datetime(&d.and_hms_opt(5, 0, 0).unwrap()).timestamp_millis(), None, String::new()));
            }
            d = d.succ_opt().unwrap();
        }
        let r = analyze(&eps, eps.last().unwrap().0 + DAY / 4, &Utc);
        assert_eq!(r.kind, "weekdays");
        // (the last one was a Friday: next Monday)
        assert_eq!(Utc.timestamp_millis_opt(r.next).unwrap().weekday().num_days_from_monday(), 0);
        // twice a week: Tuesday and Friday
        let mut eps = every(2026, 1, 6, 7, 8);
        eps.extend(every(2026, 1, 9, 7, 8));
        let r = analyze(&eps, ms(2026, 3, 1, 12), &Utc);
        assert_eq!((r.kind.as_str(), r.days.clone()), ("weekly", vec![1, 4]));
        // monthly around the 15th
        let eps = at(&[(2025, 9, 15), (2025, 10, 14), (2025, 11, 15), (2025, 12, 16), (2026, 1, 15), (2026, 2, 14)]);
        let r = analyze(&eps, ms(2026, 2, 20, 12), &Utc);
        assert_eq!((r.kind.as_str(), r.dom), ("monthly", 15));
        assert_eq!(r.next, ms(2026, 3, 15, 6));
        // trailers and bonus episodes do not count; double releases on one day count once
        let mut eps = every(2026, 1, 7, 7, 8);
        eps.push((ms(2026, 1, 20, 9), None, "bonus".into()));
        eps.push((ms(2026, 1, 21, 9), None, String::new()));
        let r = analyze(&eps, ms(2026, 3, 2, 12), &Utc);
        assert_eq!(r.kind, "weekly");
    }

    /// A declared schedule (since 3.5.6)
    fn uf(rrule: &str, dtstart: i64, complete: bool) -> crate::feedparse::UpdateFreq {
        crate::feedparse::UpdateFreq { label: "Every Tuesday".into(), rrule: rrule.into(), dtstart, complete }
    }

    #[test]
    fn declared_schedule() {
        let tue = |m, d| (ms(2026, m, d, 7), None, String::new());
        let eps = vec![tue(2, 17), tue(2, 24), tue(3, 3)];
        // too few episodes for an own rhythm: the declared one counts - weekly on Tuesday at 7 (the hour of DTSTART)
        let u = uf("FREQ=WEEKLY;BYDAY=TU", ms(2026, 1, 6, 7), false);
        let r = analyze_with(&eps, Some(&u), ms(2026, 3, 5, 12), &Utc);
        assert_eq!((r.source.as_str(), r.kind.as_str(), r.days.clone(), r.hour, r.state.as_str()), ("feed", "weekly", vec![1], Some(7), "active"));
        assert_eq!(r.next, ms(2026, 3, 10, 7));
        assert_eq!(r.label, "Every Tuesday");
        // without BYDAY: the weekday of DTSTART; a DTSTART at midnight UTC has no hour
        let r = analyze_with(&eps, Some(&uf("FREQ=WEEKLY", ms(2026, 1, 6, 0), false)), ms(2026, 3, 5, 12), &Utc);
        assert_eq!((r.days.clone(), r.hour), (vec![1], None));
        // finished podcast
        let r = analyze_with(&eps, Some(&uf("", 0, true)), ms(2026, 3, 5, 12), &Utc);
        assert_eq!((r.state.as_str(), r.next), ("complete", 0));
        // the plan ended (UNTIL, or COUNT releases from DTSTART): the end of a season
        let r = analyze_with(&eps, Some(&uf("FREQ=WEEKLY;BYDAY=TU;UNTIL=20260303", 0, false)), ms(2026, 3, 5, 12), &Utc);
        assert_eq!((r.state.as_str(), r.next), ("ended", 0));
        let mut eps10 = eps.clone();
        eps10.push(tue(3, 10));
        let r = analyze_with(&eps10, Some(&uf("FREQ=WEEKLY;COUNT=10", ms(2026, 1, 6, 7), false)), ms(2026, 3, 12, 12), &Utc);
        assert_eq!(r.state, "ended");
        // the podcast does not keep to its plan: a pause, as with the own analysis
        let r = analyze_with(&eps, Some(&u), ms(2026, 4, 20, 12), &Utc);
        assert_eq!((r.state.as_str(), r.next), ("pause", 0));
        // the episodes clearly follow another rhythm (weekly, the feed says daily): the own analysis stays, the text beside it
        let mon: Vec<_> = (0..8).map(|k| (ms(2026, 1, 5, 6) + k * 7 * DAY, None, String::new())).collect();
        let r = analyze_with(&mon, Some(&uf("FREQ=DAILY", 0, false)), ms(2026, 2, 25, 12), &Utc);
        assert_eq!((r.source.as_str(), r.kind.as_str(), r.label.as_str()), ("", "weekly", "Every Tuesday"));
        // a rule the app does not understand: also the own analysis
        let r = analyze_with(&mon, Some(&uf("FREQ=MONTHLY;BYDAY=1MO", 0, false)), ms(2026, 2, 25, 12), &Utc);
        assert_eq!((r.source.as_str(), r.kind.as_str()), ("", "weekly"));
        // weekdays and every two weeks
        let r = analyze_with(&eps, Some(&uf("FREQ=DAILY;BYDAY=MO,TU,WE,TH,FR", 0, false)), ms(2026, 3, 3, 12), &Utc);
        // (no DTSTART and too few episodes for a usual hour: noon)
        assert_eq!((r.kind.as_str(), r.next), ("weekdays", ms(2026, 3, 4, 12)));
        let r = analyze_with(&[tue(2, 24)], Some(&uf("FREQ=WEEKLY;INTERVAL=2;BYDAY=TU", ms(2026, 2, 24, 7), false)), ms(2026, 2, 26, 12), &Utc);
        assert_eq!((r.kind.as_str(), r.next), ("biweekly", ms(2026, 3, 10, 7)));
    }
}
