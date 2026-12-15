//! Date formatting without pulling in a date crate.

/// Format as `YYYY-MM-DD HH:MM` in the given UTC offset (seconds).
pub fn format(seconds: i64, offset: i32) -> String {
    let t = seconds + offset as i64;
    let days = t.div_euclid(86_400);
    let secs = t.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", secs / 3600, (secs % 3600) / 60)
}

/// Same, with the offset appended (`+09:00`).
pub fn format_with_offset(seconds: i64, offset: i32) -> String {
    let sign = if offset < 0 { '-' } else { '+' };
    let o = offset.unsigned_abs();
    format!("{} {sign}{:02}:{:02}", format(seconds, offset), o / 3600, (o % 3600) / 60)
}

/// Korea Standard Time (UTC+9). All dates in the UI are shown in KST.
pub const KST: i32 = 9 * 3600;

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Commit list date in KST:
/// within 30 days → `n초 전` / `n분 전` / `n시간 전` / `n일 전`,
/// within a year → `M월 D일 HH:MM`, older → `YYYY년 M월 D일`.
pub fn format_list(seconds: i64, now: i64) -> String {
    let ago = now - seconds;
    if (0..30 * 86_400).contains(&ago) {
        return match ago {
            0..60 => format!("{ago}초 전"),
            60..3600 => format!("{}분 전", ago / 60),
            3600..86_400 => format!("{}시간 전", ago / 3600),
            _ => format!("{}일 전", ago / 86_400),
        };
    }
    let t = seconds + KST as i64;
    let (y, m, d) = civil_from_days(t.div_euclid(86_400));
    let secs = t.rem_euclid(86_400);
    // Future timestamps (clock skew) also use the short form.
    if ago < 365 * 86_400 {
        format!("{m}월 {d}일 {:02}:{:02}", secs / 3600, (secs % 3600) / 60)
    } else {
        format!("{y}년 {m}월 {d}일")
    }
}

/// Full KST date for the inspector: `YYYY년 M월 D일 HH:MM:SS (KST)`.
pub fn format_full_kst(seconds: i64) -> String {
    let t = seconds + KST as i64;
    let (y, m, d) = civil_from_days(t.div_euclid(86_400));
    let s = t.rem_euclid(86_400);
    format!("{y}년 {m}월 {d}일 {:02}:{:02}:{:02} (KST)", s / 3600, (s % 3600) / 60, s % 60)
}

/// Howard Hinnant's days → civil date algorithm.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    #[test]
    fn known() {
        assert_eq!(super::format(0, 0), "1970-01-01 00:00");
        assert_eq!(super::format(1_765_756_800, 9 * 3600), "2025-12-15 09:00");
    }

    #[test]
    fn list_format() {
        use super::format_list as f;
        // 2026-12-15 06:00 UTC = 15:00 KST
        let now = 1_797_314_400;
        assert_eq!(f(now - 5, now), "5초 전");
        assert_eq!(f(now - 125, now), "2분 전");
        assert_eq!(f(now - 3 * 3600, now), "3시간 전");
        assert_eq!(f(now - 29 * 86_400, now), "29일 전");
        // 40 days ago → 2026-11-05 15:00 KST
        assert_eq!(f(now - 40 * 86_400, now), "11월 5일 15:00");
        // KST crosses midnight: 2026-06-30 16:30 UTC = 7월 1일 01:30 KST
        assert_eq!(f(1_782_837_000, now), "7월 1일 01:30");
        assert_eq!(f(now - 400 * 86_400, now), "2025년 11월 10일");
        // Clock skew (future) falls back to an absolute date.
        assert_eq!(f(now + 60, now), "12월 15일 15:01");
        assert_eq!(super::format_full_kst(now), "2026년 12월 15일 15:00:00 (KST)");
    }
}
