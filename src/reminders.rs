//! Calendar reminders: a tiny natural-language parser ("call mum 6pm", "6h30pm",
//! "họp nhóm 8h sáng mai", "thứ 6 19:30 đá bóng", "in 30 min tea") and their storage.
//!
//! The parser is hand-written on purpose: a few hundred lines, no regex or NLP crate, and it
//! runs only when a reminder is typed. It understands English and Vietnamese time/date words.

use serde::{Deserialize, Serialize};

/// What the empty field shows how to type. Dates are day/month: no month 25, so Christmas says so.
pub const EXAMPLE_EN: &str = "meeting 3pm 25/12";
pub const EXAMPLE_VI: &str = "họp 3h chiều 25/12";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reminder {
    pub id: u64,
    pub text: String,
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    /// Already shown (it stays listed, dimmed, for that day).
    #[serde(default)]
    pub fired: bool,
    /// Came due hours before the app could show it (the PC was off): it stays listed until it is
    /// deleted, for a month at most.
    #[serde(default)]
    pub missed: bool,
}

impl Reminder {
    /// Still belongs in the list on `today` (a `day_number`).
    pub fn is_current(&self, today: i64) -> bool {
        let day = day_number(self.year, self.month, self.day);
        day >= today || ((!self.fired || self.missed) && day >= today - 30)
    }

    /// Minutes since 1970-01-01 local time, for ordering and due checks.
    pub fn stamp(&self) -> i64 {
        day_number(self.year, self.month, self.day) * 1440 + (self.hour * 60 + self.minute) as i64
    }
}

/// Local "now" as `(year, month, day, hour, minute)`.
pub type Now = (i32, u32, u32, u32, u32);

pub fn now_stamp(n: Now) -> i64 {
    day_number(n.0, n.1, n.2) * 1440 + (n.3 * 60 + n.4) as i64
}

/// Days since 1970-01-01 (proleptic Gregorian).
pub fn day_number(y: i32, m: u32, d: u32) -> i64 {
    let y = (if m <= 2 { y - 1 } else { y }) as i64;
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Inverse of [`day_number`].
pub fn from_day_number(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let y = (yoe + era * 400 + if m <= 2 { 1 } else { 0 }) as i32;
    (y, m, d)
}

/// 0 = Monday .. 6 = Sunday.
fn weekday_mon0(day: i64) -> i64 {
    (day + 3).rem_euclid(7)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    pub text: String,
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
}

fn mark(used: &mut [bool], from: usize, count: usize) {
    let end = (from + count).min(used.len());
    used[from..end].iter_mut().for_each(|u| *u = true);
}

fn is_num(s: &str) -> bool {
    !s.is_empty() && s.len() <= 4 && s.chars().all(|c| c.is_ascii_digit())
}

/// "6", "6pm", "6:30", "6.30pm", "6h30", "18h", "6g30", "6h30pm" -> (hour, minute, meridiem)
/// where meridiem is Some(true) for pm. `strict` = must carry a time marker (h, :, am/pm).
fn parse_clock(tok: &str, strict: bool) -> Option<(u32, u32, Option<bool>)> {
    let mut t = tok;
    let mut mer = None;
    for (suf, pm) in [("pm", true), ("am", false), ("p.m.", true), ("a.m.", false)] {
        if let Some(rest) = t.strip_suffix(suf) {
            t = rest;
            mer = Some(pm);
            break;
        }
    }
    let (h, m, marked) = if let Some(i) = t.find([':', '.', 'h', 'g']) {
        let (a, b) = (&t[..i], &t[i + 1..]);
        let b = b.strip_suffix('p').unwrap_or(b);
        let mm = if b.is_empty() { 0 } else if b.len() == 2 && is_num(b) { b.parse().ok()? } else { return None };
        if !is_num(a) || a.len() > 2 {
            return None;
        }
        (a.parse::<u32>().ok()?, mm, true)
    } else if is_num(t) && t.len() <= 2 {
        (t.parse::<u32>().ok()?, 0, mer.is_some())
    } else {
        return None;
    };
    if strict && !marked {
        return None;
    }
    if h > 23 || m > 59 || (mer.is_some() && !(1..=12).contains(&h)) {
        return None;
    }
    Some((h, m, mer))
}

fn apply_meridiem(h: u32, pm: Option<bool>) -> u32 {
    match pm {
        Some(true) if h < 12 => h + 12,
        Some(false) if h == 12 => 0,
        _ => h,
    }
}

fn weekday_word(t: &str) -> Option<i64> {
    Some(match t {
        "monday" | "mon" | "t2" => 0,
        "tuesday" | "tue" | "tues" | "t3" => 1,
        "wednesday" | "wed" | "t4" => 2,
        "thursday" | "thu" | "thur" | "thurs" | "t5" => 3,
        "friday" | "fri" | "t6" => 4,
        "saturday" | "sat" | "t7" => 5,
        "sunday" | "sun" | "cn" => 6,
        _ => return None,
    })
}

/// Vietnamese "thứ <n>": 2..7 or hai..bảy.
fn thu_number(t: &str) -> Option<i64> {
    Some(match t {
        "2" | "hai" => 0,
        "3" | "ba" => 1,
        "4" | "tư" | "tu" => 2,
        "5" | "năm" | "nam" => 3,
        "6" | "sáu" | "sau" => 4,
        "7" | "bảy" | "bay" => 5,
        _ => return None,
    })
}

/// Parses a typed reminder. `default_day` is the day picked in the calendar (or today).
/// Returns None when nothing is left to remind about.
pub fn parse(input: &str, now: Now, default_day: (i32, u32, u32)) -> Option<Parsed> {
    let raw: Vec<&str> = input.split_whitespace().collect();
    let low: Vec<String> = raw
        .iter()
        .map(|w| w.trim_matches(|c: char| c == ',' || c == '!' || c == '?').to_lowercase())
        .collect();
    let n = low.len();
    let mut used = vec![false; n];
    let today = day_number(now.0, now.1, now.2);
    let mut day: Option<i64> = None;
    let mut time: Option<(u32, u32)> = None;
    let mut rel_min: Option<i64> = None;
    let mut meridiem: Option<bool> = None;
    let mut hour_hint: Option<&'static str> = None;

    let mut i = 0;
    while i < n {
        let t = low[i].as_str();
        let next = low.get(i + 1).map(String::as_str);
        let next2 = low.get(i + 2).map(String::as_str);
        // ---- relative: "in 30 min", "sau 2 tiếng", "30 phút nữa", "2h nữa"
        if matches!(t, "in" | "sau") && next.is_some_and(is_num) {
            let unit = next2.unwrap_or("");
            let mult = unit_minutes(unit);
            if let (Some(mult), Ok(v)) = (mult, next.unwrap_or("").parse::<i64>()) {
                rel_min = Some(v * mult);
                mark(&mut used, i, 3);
                if low.get(i + 3).is_some_and(|w| w == "nữa") {
                    used[i + 3] = true;
                }
                i += 3;
                continue;
            }
        }
        if is_num(t) && next.is_some_and(|u| unit_minutes(u).is_some()) && next2 == Some("nữa") {
            if let (Some(mult), Ok(v)) = (unit_minutes(next.unwrap_or("")), t.parse::<i64>()) {
                rel_min = Some(v * mult);
                mark(&mut used, i, 3);
                i += 3;
                continue;
            }
        }
        // ---- day words
        let mut took = 0;
        match t {
            "today" | "tonight" => {
                day = Some(today);
                took = 1;
                if t == "tonight" {
                    meridiem = Some(true);
                }
            }
            "tomorrow" | "tmr" | "tmrw" | "mai" => {
                day = Some(today + 1);
                took = 1;
            }
            "hôm" | "hom" if matches!(next, Some("nay")) => {
                day = Some(today);
                took = 2;
            }
            "ngày" | "ngay" if matches!(next, Some("mai")) => {
                day = Some(today + 1);
                took = 2;
            }
            "ngày" | "ngay" if matches!(next, Some("kia")) => {
                day = Some(today + 2);
                took = 2;
            }
            "mốt" => {
                day = Some(today + 2);
                took = 1;
            }
            "chủ" | "chu" if matches!(next, Some("nhật") | Some("nhat")) => {
                day = Some(next_weekday(today, 6));
                took = 2;
            }
            "thứ" | "thu" if next.and_then(thu_number).is_some() => {
                day = Some(next_weekday(today, thu_number(next.unwrap_or("")).unwrap_or(0)));
                took = 2;
            }
            _ => {
                if let Some(wd) = weekday_word(t) {
                    day = Some(next_weekday(today, wd));
                    took = 1;
                } else if let Some(d) = parse_date(t, now) {
                    day = Some(d);
                    took = 1;
                }
            }
        }
        if took > 0 {
            mark(&mut used, i, took);
            // "on"/"ngày"/"vào" right before a date word belongs to it
            if i > 0 && matches!(low[i - 1].as_str(), "on" | "vào" | "next" | "this") {
                used[i - 1] = true;
            }
            i += took;
            continue;
        }
        // ---- part-of-day words (set am/pm for a bare hour). Only next to a time or day
        // ("8h sáng", "tối nay", "sáng mai 8h"), so "ăn trưa" stays in the text.
        let near_time = (i > 0 && used[i - 1])
            || matches!(next, Some("nay" | "mai" | "today" | "tomorrow" | "tmr"));
        if matches!(next, Some("nay")) && near_time && is_part_of_day(t) {
            day = Some(today);
            used[i + 1] = true;
        }
        match t {
            _ if is_part_of_day(t) && !near_time => {}
            "sáng" | "sang" | "morning" => {
                meridiem = Some(false);
                hour_hint = Some("am");
                used[i] = true;
                i += 1;
                continue;
            }
            "chiều" | "chieu" | "tối" | "toi" | "evening" | "afternoon" => {
                meridiem = Some(true);
                hour_hint = Some("pm");
                used[i] = true;
                i += 1;
                continue;
            }
            "trưa" | "trua" | "noon" => {
                hour_hint = Some("noon");
                used[i] = true;
                i += 1;
                continue;
            }
            "đêm" | "dem" | "night" => {
                hour_hint = Some("night");
                used[i] = true;
                i += 1;
                continue;
            }
            "pm" | "am" if i > 0 && used[i - 1] && time.is_some() => {
                meridiem = Some(t == "pm");
                used[i] = true;
                i += 1;
                continue;
            }
            _ => {}
        }
        // ---- clock times
        let prev_at = i > 0 && matches!(low[i - 1].as_str(), "at" | "lúc" | "luc" | "@");
        let after_ampm = matches!(next, Some("pm") | Some("am"));
        let after_gio = matches!(next, Some("giờ") | Some("gio") | Some("h"));
        if time.is_none() {
            if let Some((h, m, mer)) = parse_clock(t, !(prev_at || after_ampm || after_gio)) {
                let mut m = m;
                let mut adv = 1;
                if after_ampm {
                    meridiem = Some(next == Some("pm"));
                    adv = 2;
                } else if after_gio {
                    adv = 2;
                    // "6 giờ 30" / "6 giờ 30 phút" / "6 giờ rưỡi"
                    if let Some(mm) = next2.filter(|w| is_num(w)).and_then(|w| w.parse::<u32>().ok()) {
                        if mm < 60 {
                            m = mm;
                            adv = 3;
                            if low.get(i + 3).is_some_and(|w| w == "phút" || w == "phut") {
                                adv = 4;
                            }
                        }
                    } else if matches!(next2, Some("rưỡi") | Some("ruoi")) {
                        m = 30;
                        adv = 3;
                    }
                } else if matches!(next, Some("rưỡi") | Some("ruoi")) && t.ends_with('h') {
                    m = 30;
                    adv = 2;
                }
                if mer.is_some() {
                    meridiem = mer;
                }
                time = Some((h, m));
                mark(&mut used, i, adv);
                if prev_at {
                    used[i - 1] = true;
                }
                i += adv;
                continue;
            }
        }
        i += 1;
    }

    // Text = what is left, without dangling filler words.
    let mut words: Vec<&str> = raw
        .iter()
        .zip(used.iter())
        .filter(|(_, u)| !**u)
        .map(|(w, _)| *w)
        .collect();
    let filler = ["at", "on", "lúc", "luc", "vào", "vao", "by", "to", "-", "–", ","];
    while words.last().is_some_and(|w| filler.contains(&w.to_lowercase().as_str())) {
        words.pop();
    }
    while words.first().is_some_and(|w| filler.contains(&w.to_lowercase().as_str()) && *w != "to") {
        words.remove(0);
    }
    let text = words.join(" ").trim().to_string();
    if text.is_empty() {
        return None;
    }

    if let Some(mins) = rel_min {
        let at = now_stamp(now) + mins;
        let (y, mo, d) = from_day_number(at.div_euclid(1440));
        let mm = at.rem_euclid(1440);
        return Some(Parsed {
            text,
            year: y,
            month: mo,
            day: d,
            hour: (mm / 60) as u32,
            minute: (mm % 60) as u32,
        });
    }

    let (mut h, m) = match time {
        Some((h, m)) => {
            let mut h = apply_meridiem(h, meridiem);
            match hour_hint {
                Some("noon") if h <= 3 => h += 12,
                Some("night") if (5..12).contains(&h) => h += 12,
                Some("night") if h == 12 => h = 0,
                _ => {}
            }
            (h, m)
        }
        None => match hour_hint {
            Some("am") => (9, 0),
            Some("noon") => (12, 0),
            Some("pm") => (18, 0),
            Some("night") => (21, 0),
            _ => (9, 0),
        },
    };
    let explicit_day = day.is_some();
    let mut d = day.unwrap_or_else(|| day_number(default_day.0, default_day.1, default_day.2));
    let now_min = (now.3 * 60 + now.4) as i64;
    // "call mum 6" typed at 14:00 with no am/pm: the next 6 o'clock, i.e. 18:00.
    if time.is_some()
        && meridiem.is_none()
        && hour_hint.is_none()
        && h < 12
        && d == today
        && (h as i64 * 60 + m as i64) <= now_min
        && ((h + 12) as i64 * 60 + m as i64) > now_min
    {
        h += 12;
    }
    // A time already gone today (no day given) means tomorrow.
    if !explicit_day && d == today && (h as i64 * 60 + m as i64) <= now_min {
        d += 1;
    }
    let (y, mo, dd) = from_day_number(d);
    Some(Parsed {
        text,
        year: y,
        month: mo,
        day: dd,
        hour: h,
        minute: m,
    })
}

fn is_part_of_day(t: &str) -> bool {
    matches!(
        t,
        "sáng" | "sang" | "morning" | "chiều" | "chieu" | "tối" | "toi" | "evening" | "afternoon"
            | "trưa" | "trua" | "noon" | "đêm" | "dem" | "night"
    )
}

fn unit_minutes(u: &str) -> Option<i64> {
    Some(match u {
        "min" | "mins" | "minute" | "minutes" | "m" | "phút" | "phut" | "p" => 1,
        "hour" | "hours" | "hr" | "hrs" | "h" | "tiếng" | "tieng" | "giờ" | "gio" => 60,
        "day" | "days" | "ngày" | "ngay" => 1440,
        _ => return None,
    })
}

/// The next `wd` (0 = Monday) after today (a week ahead when it is today).
fn next_weekday(today: i64, wd: i64) -> i64 {
    let cur = weekday_mon0(today);
    let mut diff = (wd - cur).rem_euclid(7);
    if diff == 0 {
        diff = 7;
    }
    today + diff
}

/// "25/12", "25/12/2026", "25-12": day first (as written in Vietnam and most of the world).
fn parse_date(t: &str, now: Now) -> Option<i64> {
    let parts: Vec<&str> = t.split(['/', '-']).collect();
    if !(2..=3).contains(&parts.len()) || !parts.iter().all(|p| is_num(p)) {
        return None;
    }
    let d: u32 = parts[0].parse().ok()?;
    let m: u32 = parts[1].parse().ok()?;
    if !(1..=31).contains(&d) || !(1..=12).contains(&m) {
        return None;
    }
    let today = day_number(now.0, now.1, now.2);
    let y = match parts.get(2) {
        Some(p) => {
            let v: i32 = p.parse().ok()?;
            if v < 100 {
                2000 + v
            } else {
                v
            }
        }
        None => {
            // Without a year: this year, or next year once the date has passed.
            let this = day_number(now.0, m, d);
            if this < today {
                now.0 + 1
            } else {
                now.0
            }
        }
    };
    let dn = day_number(y, m, d);
    (from_day_number(dn) == (y, m, d)).then_some(dn)
}

// ---------------------------------------------------------------- storage

fn store_path() -> std::path::PathBuf {
    crate::config::app_data_dir().join("reminders.json")
}

pub fn load() -> Vec<Reminder> {
    std::fs::read_to_string(store_path())
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<Reminder>>(&s).ok())
        .unwrap_or_default()
}

pub fn save(list: &[Reminder]) {
    let path = store_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(json) = serde_json::to_string_pretty(list) {
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() && std::fs::rename(&tmp, &path).is_err() {
            let _ = std::fs::remove_file(&path);
            let _ = std::fs::rename(&tmp, &path);
        }
        crate::config::keep_spare("reminders.json");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Monday 14 Dec 2026, 14:00
    const NOW: Now = (2026, 12, 14, 14, 0);
    const TODAY: (i32, u32, u32) = (2026, 12, 14);

    fn p(s: &str) -> Parsed {
        parse(s, NOW, TODAY).unwrap_or_else(|| panic!("no parse for {s}"))
    }

    #[test]
    fn reminders_leave_the_day_after_unless_missed() {
        let today = day_number(2026, 12, 16);
        let rm = |day, fired, missed| Reminder {
            id: 1,
            text: String::new(),
            year: 2026,
            month: 12,
            day,
            hour: 9,
            minute: 0,
            fired,
            missed,
        };
        assert!(rm(17, false, false).is_current(today));
        assert!(rm(16, true, false).is_current(today), "over, but still today");
        assert!(!rm(15, true, false).is_current(today));
        assert!(rm(15, false, false).is_current(today), "not looked at yet");
        assert!(rm(15, true, true).is_current(today), "missed while the PC was off");
        assert!(!rm(15, true, true).is_current(today + 30));
    }

    #[test]
    fn english_times() {
        let r = p("call mum 6pm");
        assert_eq!((r.text.as_str(), r.day, r.hour, r.minute), ("call mum", 14, 18, 0));
        for (s, text) in [(EXAMPLE_EN, "meeting"), (EXAMPLE_VI, "họp")] {
            let r = p(s);
            assert_eq!((r.text.as_str(), r.month, r.day, r.hour, r.minute), (text, 12, 25, 15, 0));
        }
        let r = p("call mum 6h30pm");
        assert_eq!((r.hour, r.minute), (18, 30));
        let r = p("dentist at 9:15am tomorrow");
        assert_eq!((r.text.as_str(), r.day, r.hour, r.minute), ("dentist", 15, 9, 15));
        let r = p("standup 9 am");
        // 9 am already passed today -> tomorrow
        assert_eq!((r.text.as_str(), r.day, r.hour), ("standup", 15, 9));
        let r = p("pay rent friday 8pm");
        assert_eq!((r.text.as_str(), r.day, r.hour), ("pay rent", 18, 20));
        let r = p("tea in 30 min");
        assert_eq!((r.text.as_str(), r.hour, r.minute), ("tea", 14, 30));
    }

    #[test]
    fn vietnamese_times() {
        let r = p("gọi mẹ 6h30 tối");
        assert_eq!((r.text.as_str(), r.day, r.hour, r.minute), ("gọi mẹ", 14, 18, 30));
        let r = p("họp nhóm 8h sáng mai");
        assert_eq!((r.text.as_str(), r.day, r.hour), ("họp nhóm", 15, 8));
        let r = p("đá bóng thứ 6 lúc 19:30");
        assert_eq!((r.text.as_str(), r.day, r.hour, r.minute), ("đá bóng", 18, 19, 30));
        let r = p("uống thuốc 30 phút nữa");
        assert_eq!((r.text.as_str(), r.hour, r.minute), ("uống thuốc", 14, 30));
        let r = p("ăn trưa 12h trưa");
        assert_eq!((r.text.as_str(), r.day, r.hour), ("ăn trưa", 15, 12));
        let r = p("ngủ 11h đêm");
        assert_eq!((r.text.as_str(), r.hour), ("ngủ", 23));
        let r = p("sinh nhật Lan 25/12 7 giờ rưỡi tối");
        assert_eq!((r.text.as_str(), r.month, r.day, r.hour, r.minute), ("sinh nhật Lan", 12, 25, 19, 30));
        let r = p("xem phim tối nay");
        assert_eq!((r.text.as_str(), r.day, r.hour), ("xem phim", 14, 18));
        let r = p("gọi bố chủ nhật 9h");
        assert_eq!((r.text.as_str(), r.day, r.hour), ("gọi bố", 20, 9));
    }

    #[test]
    fn bare_hour_picks_the_next_one_and_text_is_required() {
        // 6 typed at 14:00 -> 18:00 today
        let r = p("call mum at 6");
        assert_eq!((r.text.as_str(), r.day, r.hour), ("call mum", 14, 18));
        // No time at all -> 09:00 of the picked day (tomorrow since 9:00 has passed)
        let r = p("buy milk");
        assert_eq!((r.day, r.hour), (15, 9));
        assert!(parse("6pm", NOW, TODAY).is_none());
        // Numbers that aren't times stay in the text
        assert_eq!(p("buy 2 apples 5pm").text, "buy 2 apples");
    }

    #[test]
    fn day_numbers_round_trip() {
        for d in [-1000i64, 0, 365, 20_436, 30_000] {
            let (y, m, dd) = from_day_number(d);
            assert_eq!(day_number(y, m, dd), d);
        }
        assert_eq!(weekday_mon0(day_number(2026, 12, 14)), 0);
    }
}
