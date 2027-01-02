//! RFC 3339 / ISO 8601 UTC 日時のパースと整形。

/// Azure DevOps が返す `creationDate` (`2024-01-15T10:30:00.123Z` 形式) を
/// unix 秒へ変換する。日付部分だけをうるう年込みで積算し、外部クレートを
/// 追加せずに済ませる。パース出来ない値は `None` を返し、呼び出し側は
/// 「打ち切り対象にしない」側へフォールバックする。
pub(crate) fn parse_rfc3339_unix(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    if bytes.len() < 19 || bytes[4] != b'-' || bytes[7] != b'-' || bytes[10] != b'T' {
        return None;
    }
    let year: i64 = text.get(0..4)?.parse().ok()?;
    let month: i64 = text.get(5..7)?.parse().ok()?;
    let day: i64 = text.get(8..10)?.parse().ok()?;
    let hour: i64 = text.get(11..13)?.parse().ok()?;
    let minute: i64 = text.get(14..16)?.parse().ok()?;
    let second: i64 = text.get(17..19)?.parse().ok()?;
    if !(1..=12).contains(&month) {
        return None;
    }
    let days_since_epoch = days_from_civil(year, month, day);
    Some(days_since_epoch * 86_400 + hour * 3_600 + minute * 60 + second)
}

/// Howard Hinnant の `days_from_civil` アルゴリズム。1970-01-01 を 0 とする
/// 通算日数をグレゴリオ暦の年月日から求める (うるう年を含めて厳密)。
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// unix 秒を ISO 8601 UTC (`YYYY-MM-DDTHH:MM:SSZ`) へ変換する。
pub(crate) fn format_rfc3339_utc(unix_secs: i64) -> String {
    let days = unix_secs.div_euclid(86_400);
    let secs = unix_secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        secs / 3600,
        (secs % 3600) / 60,
        secs % 60
    )
}
