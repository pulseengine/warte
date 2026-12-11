//! Is now inside one of a person's decision windows (REQ-OWNERACT-008)?
//! The schedule's `windows` are local wall-clock spans in its `timezone`
//! (UTC when unset); an `off` period has no window. The offset of a zone at
//! an instant comes from the system's time zone database (TZif files, with
//! the POSIX rule in their footer for instants after the last transition),
//! read here because warte has no time zone dependency.

use chrono::{Datelike, NaiveDate, NaiveDateTime, Timelike, Weekday};
use serde_json::Value;

const DAYS: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];

/// The start (unix seconds, UTC) of the window holding `now`, or None when
/// `now` is in no window, in an off period, or the zone cannot be read.
pub fn window_start(doc: &Value, now: i64) -> Option<i64> {
    let tz = doc["timezone"].as_str().unwrap_or("UTC").to_string();
    window_start_with(doc, now, |t| offset_at(&tz, t))
}

/// [`window_start`] with the zone's offset (seconds east of UTC) at an
/// instant given by `offset`.
pub fn window_start_with(
    doc: &Value,
    now: i64,
    offset: impl Fn(i64) -> Option<i64>,
) -> Option<i64> {
    if in_off(doc, now) {
        return None;
    }
    let local = now + offset(now)?;
    let dt = chrono::DateTime::from_timestamp(local, 0)?.naive_utc();
    let m = i64::from(dt.hour()) * 60 + i64::from(dt.minute());
    let today = dt.date();
    let yesterday = today.pred_opt()?;
    let mut best: Option<i64> = None;
    for span in doc["windows"].as_array()? {
        let (Some(from), Some(to)) = (minutes(&span["from"]), minutes(&span["to"])) else {
            continue;
        };
        let day_ok = |d: NaiveDate| match span["days"].as_array() {
            None => true,
            Some(a) => a
                .iter()
                .any(|x| x.as_str() == Some(DAYS[d.weekday().num_days_from_monday() as usize])),
        };
        let start_day = if from < to {
            (from <= m && m < to).then_some(today)
        } else if m >= from {
            Some(today)
        } else if m < to {
            Some(yesterday)
        } else {
            None
        };
        let Some(d) = start_day.filter(|d| day_ok(*d)) else {
            continue;
        };
        let start_local = d.and_hms_opt(0, 0, 0)?.and_utc().timestamp() + from * 60;
        let start = to_utc(start_local, &offset)?;
        best = Some(best.map_or(start, |b: i64| b.min(start)));
    }
    best
}

/// A local wall-clock instant to UTC, independent of when it is asked.
fn to_utc(local: i64, offset: &impl Fn(i64) -> Option<i64>) -> Option<i64> {
    let first = local - offset(local)?;
    Some(local - offset(first)?)
}

fn minutes(v: &Value) -> Option<i64> {
    let s = v.as_str()?;
    let (h, m) = s.split_once(':')?;
    Some(h.parse::<i64>().ok()? * 60 + m.parse::<i64>().ok()?)
}

fn in_off(doc: &Value, now: i64) -> bool {
    doc["off"].as_array().is_some_and(|a| {
        a.iter().any(|p| {
            let at = |k: &str| p[k].as_str().and_then(super::instant);
            matches!((at("from"), at("to")), (Some(f), Some(t)) if f <= now && now < t)
        })
    })
}

/// The offset (seconds east of UTC) of `tz` at `t`: 0 for UTC, else from
/// the system's zone file; None when it cannot be read.
pub fn offset_at(tz: &str, t: i64) -> Option<i64> {
    if tz == "UTC" {
        return Some(0);
    }
    if !super::known_timezone(tz) {
        return None;
    }
    let bytes = super::ZONEINFO
        .iter()
        .find_map(|d| std::fs::read(std::path::Path::new(d).join(tz)).ok())?;
    tzif_offset(&bytes, t)
}

fn be32(b: &[u8], at: usize) -> Option<i64> {
    let s = b.get(at..at + 4)?;
    Some(i64::from(i32::from_be_bytes([s[0], s[1], s[2], s[3]])))
}

fn be64(b: &[u8], at: usize) -> Option<i64> {
    let s = b.get(at..at + 8)?;
    Some(i64::from_be_bytes(s.try_into().ok()?))
}

/// The offset at `t` from a TZif file (RFC 8536): the 64-bit block of a
/// version 2+ file, and its footer rule after the last transition.
pub fn tzif_offset(b: &[u8], t: i64) -> Option<i64> {
    if b.get(..4)? != b"TZif" {
        return None;
    }
    let counts = |at: usize| -> Option<[usize; 6]> {
        let mut c = [0usize; 6];
        for (i, x) in c.iter_mut().enumerate() {
            *x = usize::try_from(be32(b, at + 20 + i * 4)?).ok()?;
        }
        Some(c)
    };
    let [isut, isstd, leap, timecnt, typecnt, charcnt] = counts(0)?;
    let v2 = b[4] >= b'2';
    let (base, tsize) = if v2 {
        let v1len = timecnt * 4 + timecnt + typecnt * 6 + charcnt + leap * 8 + isstd + isut;
        (44 + v1len, 8)
    } else {
        (0, 4)
    };
    let [isut, isstd, leap, timecnt, typecnt, charcnt] = if v2 {
        counts(base)?
    } else {
        [isut, isstd, leap, timecnt, typecnt, charcnt]
    };
    let data = base + 44;
    let times = data;
    let idx = times + timecnt * tsize;
    let types = idx + timecnt;
    let ttinfo = |i: usize| -> Option<(i64, bool)> {
        let at = types + i * 6;
        Some((be32(b, at)?, *b.get(at + 4)? != 0))
    };
    let time = |i: usize| -> Option<i64> {
        if tsize == 8 {
            be64(b, times + i * 8)
        } else {
            be32(b, times + i * 4)
        }
    };
    let end = types + typecnt * 6 + charcnt + leap * (tsize + 4) + isstd + isut;
    let footer = if v2 {
        b.get(end..).and_then(|f| {
            let f = std::str::from_utf8(f).ok()?;
            let f = f.strip_prefix('\n')?;
            Some(f.split('\n').next()?.to_string())
        })
    } else {
        None
    };
    let footer = footer.filter(|f| !f.is_empty());
    let type_of = |i: usize| -> Option<i64> { ttinfo(usize::from(*b.get(idx + i)?)).map(|x| x.0) };
    if timecnt == 0 || t >= time(timecnt - 1)? {
        return match (&footer, timecnt) {
            (Some(f), _) => posix_offset(f, t),
            (None, 0) => ttinfo(0).map(|x| x.0),
            (None, n) => type_of(n - 1),
        };
    }
    if t < time(0)? {
        // before the first transition: the first standard-time type
        return (0..typecnt)
            .filter_map(ttinfo)
            .find(|x| !x.1)
            .or_else(|| ttinfo(0))
            .map(|x| x.0);
    }
    let mut last = 0;
    for i in 0..timecnt {
        if time(i)? <= t {
            last = i;
        } else {
            break;
        }
    }
    type_of(last)
}

/// `[+-]hh[:mm[:ss]]` in seconds.
fn hms(s: &str) -> Option<(i64, &str)> {
    let (sign, s) = match s.as_bytes().first()? {
        b'-' => (-1, &s[1..]),
        b'+' => (1, &s[1..]),
        _ => (1, s),
    };
    let end = s
        .find(|c: char| !(c.is_ascii_digit() || c == ':'))
        .unwrap_or(s.len());
    let mut parts = s[..end].split(':');
    let h: i64 = parts.next()?.parse().ok()?;
    let m: i64 = parts.next().map_or(Some(0), |x| x.parse().ok())?;
    let sec: i64 = parts.next().map_or(Some(0), |x| x.parse().ok())?;
    Some((sign * (h * 3600 + m * 60 + sec), &s[end..]))
}

/// A zone abbreviation: letters, or `<…>`.
fn abbr(s: &str) -> Option<&str> {
    if let Some(r) = s.strip_prefix('<') {
        return Some(&r[r.find('>')? + 1..]);
    }
    let end = s
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(s.len());
    (end >= 3).then(|| &s[end..])
}

/// `Mm.w.d`: the day in `year`.
fn rule_day(r: &str, year: i32) -> Option<NaiveDate> {
    let r = r.strip_prefix('M')?;
    let mut p = r.split('.');
    let m: u32 = p.next()?.parse().ok()?;
    let w: u8 = p.next()?.parse().ok()?;
    let d: u32 = p.next()?.parse().ok()?;
    let wd = Weekday::try_from(u8::try_from((d + 6) % 7).ok()?).ok()?;
    if w == 5 {
        NaiveDate::from_weekday_of_month_opt(year, m, wd, 5)
            .or_else(|| NaiveDate::from_weekday_of_month_opt(year, m, wd, 4))
    } else {
        NaiveDate::from_weekday_of_month_opt(year, m, wd, w)
    }
}

/// The offset at `t` of a POSIX TZ rule such as `CET-1CEST,M3.5.0,M10.5.0/3`
/// (the `Mm.w.d` form; another form counts as standard time all year).
pub fn posix_offset(rule: &str, t: i64) -> Option<i64> {
    let rest = abbr(rule)?;
    let (std_west, rest) = hms(rest)?;
    let std = -std_west;
    if rest.is_empty() {
        return Some(std);
    }
    let rest = abbr(rest)?;
    let (dst, rest) = if rest.starts_with(',') || rest.is_empty() {
        (std + 3600, rest)
    } else {
        let (w, r) = hms(rest)?;
        (-w, r)
    };
    let mut parts = rest.strip_prefix(',')?.split(',');
    let (start, end) = (parts.next()?, parts.next()?);
    let split = |p: &str| -> Option<(String, i64)> {
        match p.split_once('/') {
            Some((d, tm)) => Some((d.to_string(), hms(tm)?.0)),
            None => Some((p.to_string(), 7200)),
        }
    };
    let ((sd, st), (ed, et)) = (split(start)?, split(end)?);
    let year = chrono::DateTime::from_timestamp(t + std, 0)?.year();
    let at = |d: &str, secs: i64, off: i64| -> Option<i64> {
        let day: NaiveDateTime = rule_day(d, year)?.and_hms_opt(0, 0, 0)?;
        Some(day.and_utc().timestamp() + secs - off)
    };
    let (Some(s), Some(e)) = (at(&sd, st, std), at(&ed, et, dst)) else {
        return Some(std);
    };
    let in_dst = if s < e {
        s <= t && t < e
    } else {
        !(e <= t && t < s)
    };
    Some(if in_dst { dst } else { std })
}
