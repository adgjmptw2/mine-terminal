//! GPT usage-limit resets and the usage numbers that come with them (mine's ui/resets.js and statusbar.js time
//! texts): Headroom's list with each Codex window taken from Codex's own read when that read is newer, one read kept
//! per account, and the texts shown for them. No gpui here (unit tests).

use serde_json::{Map, Value, json};

/// Unix seconds from "2026-12-14T05:13:00.000Z" / "+09:00" / "2026-12-14 14:13:00", or a number of seconds.
pub fn parse_time(v: &Value) -> Option<i64> {
    if let Some(n) = v.as_f64() {
        return Some(n as i64);
    }
    let s = v.as_str()?.trim();
    let num = |a: usize, b: usize| s.get(a..b)?.parse::<i64>().ok();
    let (y, mo, d, h, mi) = (num(0, 4)?, num(5, 7)?, num(8, 10)?, num(11, 13)?, num(14, 16)?);
    // Seconds are optional ("14:13+09:00").
    let (sec, after) = if s.get(16..17) == Some(":") { (num(17, 19)?, 19) } else { (0, 16) };
    // The zone after the seconds (and any fraction): Z or ±HH:MM.
    let rest = s.get(after..).unwrap_or("");
    let rest = rest.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    let offset = match rest.chars().next() {
        Some(sign @ ('+' | '-')) => {
            let oh = rest.get(1..3)?.parse::<i64>().ok()?;
            let om = rest.get(4..6).and_then(|m| m.parse::<i64>().ok()).unwrap_or(0);
            (oh * 3600 + om * 60) * if sign == '-' { -1 } else { 1 }
        }
        _ => 0,
    };
    Some(days_from_civil(y, mo, d) * 86400 + h * 3600 + mi * 60 + sec - offset)
}

/// Days from 1970-01-01 (Howard Hinnant's days_from_civil).
pub(crate) fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let (yy, mm) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let doy = (153 * mm + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// (year, month, day) of a day count from 1970-01-01 (civil_from_days).
pub fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// "2026-12-09T12:50:00.000Z" (JavaScript's toISOString) for Unix seconds.
pub fn iso(sec: i64) -> String {
    let (y, m, d) = civil(sec.div_euclid(86400));
    let t = sec.rem_euclid(86400);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.000Z", t / 3600, t % 3600 / 60, t % 60)
}

pub fn now_s() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Seconds the local clock is ahead of UTC now (Korea: 32400).
pub fn local_offset() -> i64 {
    let local = parse_time(&Value::from(nook::pipeline::local_now())).unwrap_or(0);
    let off = local - now_s();
    // The two clocks were read a moment apart: whole minutes.
    (off as f64 / 60.).round() as i64 * 60
}

/// "2시간 10분" / "4일 6시간" / "35분" from `now` until `at`, or "" (mine's timeLeft).
pub fn time_left(at: Option<i64>, now: i64) -> String {
    let Some(at) = at else { return String::new() };
    let mins = ((at - now) as f64 / 60.).round().max(0.) as i64;
    if mins >= 1440 {
        format!("{}일 {}시간", mins / 1440, (mins % 1440) / 60)
    } else if mins >= 60 {
        format!("{}시간 {}분", mins / 60, mins % 60)
    } else {
        format!("{mins}분")
    }
}

/// "12/26" for Unix seconds, local time.
fn day(sec: i64, offset: i64) -> String {
    let (_, m, d) = civil((sec + offset).div_euclid(86400));
    format!("{m}/{d}")
}

/// "초기화 14:30 (2시간 5분 후)", the date first when it is not today; "" without a time (mine's resetHint).
pub fn reset_hint(at: Option<i64>, now: i64, offset: i64) -> String {
    let Some(at) = at else { return String::new() };
    let date = if (at + offset).div_euclid(86400) == (now + offset).div_euclid(86400) { String::new() } else { format!("{} ", day(at, offset)) };
    let t = (at + offset).rem_euclid(86400);
    format!("초기화 {date}{:02}:{:02} ({} 후)", t / 3600, t % 3600 / 60, time_left(Some(at), now))
}

/// A JSON value JavaScript would call true (a missing key, null, false, 0 and "" are not).
fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0. && !f.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

/// Headroom's usage list, with each Codex window taken from the app server's read when that read is newer than
/// Headroom's (Headroom only sees Codex numbers when Codex runs; a reset shows at once this way). A reset time
/// already passed reads 0 %.
pub fn merge_usage(headroom: &[Value], resets: &[Value], now_ms: i64) -> Vec<Value> {
    let mut out: Vec<Value> = headroom.to_vec();
    for r in resets {
        let measured = r.get("measured_at").and_then(Value::as_f64).filter(|m| *m != 0.);
        let windows = r.get("windows").and_then(Value::as_object);
        let (Some(measured), Some(windows)) = (measured, windows) else { continue };
        if str_of(r, "vendor") != Some("codex") || truthy(r.get("error")) {
            continue;
        }
        let name = str_of(r, "name").unwrap_or_default();
        let i = match out.iter().position(|u| str_of(u, "vendor") == Some("codex") && str_of(u, "name") == Some(name)) {
            Some(i) => i,
            None => {
                out.push(json!({"vendor": "codex", "name": name, "windows": {}}));
                out.len() - 1
            }
        };
        let u = &mut out[i];
        if !u.get("windows").is_some_and(Value::is_object) {
            u["windows"] = Value::Object(Map::new());
        }
        let had_windows = u["windows"].as_object_mut().expect("an object just above");
        for (key, w) in windows {
            let had_at = had_windows.get(key).and_then(|h| h.get("measured_at")).and_then(parse_time);
            if had_at.is_some_and(|t| t != 0 && t as f64 >= measured) {
                continue;
            }
            let reset = w.get("resets_at").and_then(Value::as_f64).filter(|s| *s != 0.);
            let passed = reset.is_some_and(|s| s * 1000. <= now_ms as f64);
            had_windows.insert(
                key.clone(),
                json!({
                    "pct": if passed { json!(0) } else { w.get("pct").cloned().unwrap_or(Value::Null) },
                    "resets_at": match reset { Some(s) if !passed => Value::from(iso(s as i64)), _ => Value::Null },
                    "stale": false,
                    "measured_at": iso(measured as i64),
                }),
            );
        }
    }
    out
}

/// Keeps one read per account and folder (mine's putReads, per account): a read replaces the last one unless it
/// began before it (`seq`; without one, measured before it): a slow round arriving after a reset was used. A read of
/// a folder the account used before is kept apart (the caller shows only the current folder's). Whether anything
/// changed.
pub fn put_reads(list: &mut Vec<Value>, reads: &[Value]) -> bool {
    let mut changed = false;
    for r in reads {
        let same = |x: &Value| ["vendor", "name", "dir"].iter().all(|k| str_of(x, k) == str_of(r, k));
        let older = |old: &Value| match (old.get("seq").and_then(Value::as_u64), r.get("seq").and_then(Value::as_u64)) {
            (Some(o), Some(n)) => n < o,
            _ => {
                let at = |x: &Value| x.get("measured_at").and_then(Value::as_f64);
                at(old).is_some_and(|o| at(r).is_none_or(|n| n < o))
            }
        };
        // A read that failed does not hide the last one that worked (its count and numbers still hold best).
        let failed_over_good = |old: &Value| r.get("error").is_some() && old.get("error").is_none();
        match list.iter().position(same) {
            Some(i) if older(&list[i]) || failed_over_good(&list[i]) => {}
            Some(i) => {
                changed |= list[i] != *r;
                list[i] = r.clone();
            }
            None => {
                list.push(r.clone());
                changed = true;
            }
        }
    }
    changed
}

/// "초기화권 1개 · 12/26까지", "초기화권 없음", or "" when not known (mine's creditText).
pub fn credit_text(r: Option<&Value>, offset: i64) -> String {
    let Some(r) = r else { return String::new() };
    if truthy(r.get("error")) {
        return String::new();
    }
    let Some(count) = r.get("count").and_then(Value::as_f64) else { return String::new() };
    if count <= 0. {
        return "초기화권 없음".into();
    }
    let until = r.get("expires_at").and_then(Value::as_f64).filter(|s| *s != 0.).map(|s| format!(" · {}까지", day(s as i64, offset)));
    format!("초기화권 {}개{}", count as i64, until.unwrap_or_default())
}

/// What using one came to (mine's outcomeText).
pub fn outcome_text(m: &Value) -> String {
    if truthy(m.get("error")) {
        let e = m.get("error").map(|e| e.as_str().map_or_else(|| e.to_string(), str::to_string)).unwrap_or_default();
        return format!("초기화권을 쓰지 못했습니다: {e}");
    }
    match str_of(m, "outcome") {
        Some("reset") => "GPT 한도를 초기화했습니다".into(),
        Some("nothingToReset") => "지금은 초기화할 한도가 없습니다".into(),
        Some("noCredit") => "초기화권이 없습니다".into(),
        Some("alreadyRedeemed") => "이미 초기화했습니다".into(),
        other => format!("초기화 결과: {}", other.unwrap_or("undefined")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_796_803_200_000; // 2026-12-09T08:00:00Z
    fn s(t: &str) -> i64 {
        parse_time(&Value::from(t)).unwrap()
    }

    #[test]
    fn times_parse_and_print_like_javascript() {
        assert_eq!(parse_time(&Value::from("1970-01-01T00:00:00Z")), Some(0));
        assert_eq!(parse_time(&Value::from("2026-12-14T05:13:00.123Z")), Some(1797225180));
        assert_eq!(parse_time(&Value::from("2026-12-14T14:13:00+09:00")), Some(1797225180));
        assert_eq!(parse_time(&Value::from(1797225180)), Some(1797225180));
        assert_eq!(parse_time(&Value::from("soon")), None);
        assert_eq!(parse_time(&Value::from("2026-12-14T14:13+09:00")), Some(1797225180), "no seconds");
        assert_eq!(parse_time(&Value::from("2026-12-14T05:13Z")), Some(1797225180));
        assert_eq!(s("2026-12-09T08:00:00Z") * 1000, NOW);
        assert_eq!(iso(1797225180), "2026-12-14T05:13:00.000Z");
        assert_eq!(iso(s("2024-02-29T23:59:59Z")), "2024-02-29T23:59:59.000Z");
        assert_eq!(iso(0), "1970-01-01T00:00:00.000Z");
    }

    #[test]
    fn a_newer_codex_read_replaces_headrooms_window_an_older_one_does_not() {
        let headroom = vec![
            json!({"vendor": "claude", "name": "default", "windows": {"five_hour": {"pct": 10, "measured_at": "2026-12-09T07:00:00Z"}}}),
            json!({"vendor": "codex", "name": "default", "windows": {
                "five_hour": {"pct": 57, "resets_at": "2026-12-09T11:04:33Z", "stale": true, "measured_at": "2026-12-09T07:17:07Z"},
                "weekly": {"pct": 90, "resets_at": "2026-12-10T07:42:15Z", "stale": true, "measured_at": "2026-12-09T07:59:00Z"},
            }}),
        ];
        let reads = vec![json!({
            "vendor": "codex", "name": "default", "count": 1, "measured_at": s("2026-12-09T07:50:00Z"),
            "windows": {"five_hour": {"pct": 3, "resets_at": s("2026-12-09T12:50:00Z")}, "weekly": {"pct": 0, "resets_at": s("2026-12-16T07:50:00Z")}},
        })];
        let out = merge_usage(&headroom, &reads, NOW);
        let codex = out.iter().find(|u| u["vendor"] == "codex").unwrap();
        assert_eq!(codex["windows"]["five_hour"]["pct"], 3, "the read is newer than Headroom's 5-hour value");
        assert_eq!(codex["windows"]["five_hour"]["stale"], false);
        assert_eq!(codex["windows"]["five_hour"]["resets_at"], "2026-12-09T12:50:00.000Z");
        assert_eq!(codex["windows"]["weekly"]["pct"], 90, "Headroom saw the weekly window after the read: it stays");
        assert_eq!(out[0]["windows"]["five_hour"]["pct"], 10, "Claude is untouched");
        assert_eq!(headroom[1]["windows"]["five_hour"]["pct"], 57, "the input is not changed");
    }

    #[test]
    fn an_unseen_account_comes_from_the_read_a_passed_reset_reads_0_errors_add_nothing() {
        let reads = vec![
            json!({"vendor": "codex", "name": "w", "measured_at": s("2026-12-09T07:00:00Z"), "windows": {"five_hour": {"pct": 70, "resets_at": s("2026-12-09T07:30:00Z")}}}),
            json!({"vendor": "codex", "name": "broken", "error": "Codex가 응답하지 않습니다", "measured_at": s("2026-12-09T07:00:00Z")}),
        ];
        let out = merge_usage(&[], &reads, NOW);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["windows"]["five_hour"], json!({"pct": 0, "resets_at": null, "stale": false, "measured_at": "2026-12-09T07:00:00.000Z"}));
    }

    #[test]
    fn reads_are_kept_one_per_account() {
        let mut list = Vec::new();
        put_reads(&mut list, &[json!({"vendor": "codex", "name": "a", "count": 2}), json!({"vendor": "codex", "name": "b", "count": 1})]);
        put_reads(&mut list, &[json!({"vendor": "codex", "name": "a", "count": 1})]);
        let seen: Vec<String> = list.iter().map(|r| format!("{}:{}", r["name"].as_str().unwrap(), r["count"])).collect();
        assert_eq!(seen, ["a:1", "b:1"]);
        // A reset used at 105 (1 left); the round measured at 100 arrives after it: the newer read stays.
        let mut list = vec![json!({"vendor": "codex", "name": "a", "count": 1, "measured_at": 105})];
        assert!(!put_reads(&mut list, &[json!({"vendor": "codex", "name": "a", "count": 2, "measured_at": 100})]));
        assert_eq!(list[0]["count"], 1);
        assert!(put_reads(&mut list, &[json!({"vendor": "codex", "name": "a", "count": 0, "measured_at": 105})]), "same second: the later one");
        assert!(!put_reads(&mut list, &[json!({"vendor": "codex", "name": "a", "count": 0, "measured_at": 105})]), "nothing new");
        // Order of beginning wins over the second: the round's read began (seq 7) before the reset ended (seq 9).
        let mut list = vec![json!({"vendor": "codex", "name": "a", "count": 1, "measured_at": 200, "seq": 9})];
        assert!(!put_reads(&mut list, &[json!({"vendor": "codex", "name": "a", "count": 2, "measured_at": 200, "seq": 7})]));
        assert!(put_reads(&mut list, &[json!({"vendor": "codex", "name": "a", "count": 1, "measured_at": 199, "seq": 10})]), "began later");
        // A late read of the folder the account used before does not take the current folder's place.
        let mut list = vec![json!({"vendor": "codex", "name": "w", "dir": "D:\\bob", "count": 0, "seq": 2})];
        put_reads(&mut list, &[json!({"vendor": "codex", "name": "w", "dir": "D:\\alice", "count": 2, "seq": 3})]);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0]["count"], 0);
    }

    #[test]
    fn texts() {
        let kst = 9 * 3600;
        assert_eq!(credit_text(Some(&json!({"count": 1, "expires_at": s("2026-12-26T05:28:18Z")})), kst), "초기화권 1개 · 12/26까지");
        assert_eq!(credit_text(Some(&json!({"count": 1, "expires_at": s("2026-12-26T20:00:00Z")})), kst), "초기화권 1개 · 12/27까지", "the local date");
        assert_eq!(credit_text(Some(&json!({"count": 0})), kst), "초기화권 없음");
        assert_eq!(credit_text(Some(&json!({"count": null})), kst), "", "not known: nothing shown");
        assert_eq!(credit_text(Some(&json!({"error": "x"})), kst), "");
        assert_eq!(credit_text(None, kst), "");
        assert_eq!(outcome_text(&json!({"outcome": "reset"})), "GPT 한도를 초기화했습니다");
        assert_eq!(outcome_text(&json!({"outcome": "noCredit"})), "초기화권이 없습니다");
        assert_eq!(outcome_text(&json!({"error": "끊김"})), "초기화권을 쓰지 못했습니다: 끊김");
        let now = s("2026-12-09T05:00:00Z");
        assert_eq!(time_left(Some(now + 2 * 3600 + 10 * 60), now), "2시간 10분");
        assert_eq!(time_left(Some(now + 4 * 86400 + 6 * 3600), now), "4일 6시간");
        assert_eq!(time_left(Some(now - 60), now), "0분");
        assert_eq!(reset_hint(Some(now + 3600 + 300), now, kst), "초기화 15:05 (1시간 5분 후)");
        assert_eq!(reset_hint(Some(now + 86400), now, kst), "초기화 12/10 14:00 (1일 0시간 후)");
        assert_eq!(reset_hint(None, now, kst), "");
    }

    #[test]
    fn a_failed_read_keeps_the_last_good_one() {
        let good = json!({"vendor": "codex", "name": "a", "dir": "D:\\a", "seq": 1, "count": 0});
        let bad = json!({"vendor": "codex", "name": "a", "dir": "D:\\a", "seq": 2, "error": "Codex가 응답하지 않습니다"});
        let mut list = Vec::new();
        assert!(put_reads(&mut list, std::slice::from_ref(&good)));
        assert!(!put_reads(&mut list, std::slice::from_ref(&bad)));
        assert_eq!(list, vec![good.clone()]);
        // With no good one yet, the error shows.
        let mut fresh = Vec::new();
        assert!(put_reads(&mut fresh, std::slice::from_ref(&bad)));
        let newer = json!({"vendor": "codex", "name": "a", "dir": "D:\\a", "seq": 3, "count": 1});
        assert!(put_reads(&mut fresh, std::slice::from_ref(&newer)));
        assert_eq!(fresh, vec![newer]);
    }
}
