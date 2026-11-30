//! Token estimates for surfaces that don't expose usage (Estimated tier, spec §8.3), and
//! timestamps with the local UTC offset (spec §7). Mirrors the extension's `src/estimate.ts`.

/// Common rule of thumb for English text with GPT/Claude-family tokenizers.
pub const CHARS_PER_TOKEN: u64 = 4;

/// Estimated tokens for a character count: `ceil(chars / 4)`.
pub fn estimate_tokens(chars: u64) -> u64 {
    chars.div_ceil(CHARS_PER_TOKEN)
}

/// ISO 8601 with milliseconds and the local UTC offset kept, e.g. `2026-10-21T14:24:05.123-07:00`.
///
/// `unix_ms` is milliseconds since the Unix epoch (UTC); `offset_minutes` is the local offset
/// east of UTC (Pacific daylight time is `-420`).
pub fn iso_with_offset(unix_ms: i64, offset_minutes: i32) -> String {
    let local_ms = unix_ms + i64::from(offset_minutes) * 60_000;
    let days = local_ms.div_euclid(86_400_000);
    let ms_of_day = local_ms.rem_euclid(86_400_000);
    let (y, m, d) = civil_from_days(days);
    let (hh, mm, ss, ms) = (
        ms_of_day / 3_600_000,
        ms_of_day / 60_000 % 60,
        ms_of_day / 1000 % 60,
        ms_of_day % 1000,
    );
    let sign = if offset_minutes >= 0 { '+' } else { '-' };
    let off = offset_minutes.unsigned_abs();
    format!(
        "{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}.{ms:03}{sign}{:02}:{:02}",
        off / 60,
        off % 60
    )
}

/// Days since 1970-01-01 to (year, month, day), proleptic Gregorian (H. Hinnant's algorithm).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_round_up() {
        assert_eq!(estimate_tokens(0), 0);
        assert_eq!(estimate_tokens(1), 1);
        assert_eq!(estimate_tokens(4), 1);
        assert_eq!(estimate_tokens(3792), 948);
        assert_eq!(estimate_tokens(3793), 949);
    }

    #[test]
    fn timestamps_keep_the_local_offset() {
        // 2026-10-21T21:24:05.123Z, shown in Pacific daylight time.
        let ms = 1_792_617_845_123;
        assert_eq!(iso_with_offset(ms, -420), "2026-10-21T14:24:05.123-07:00");
        assert_eq!(iso_with_offset(ms, 0), "2026-10-21T21:24:05.123+00:00");
        assert_eq!(iso_with_offset(ms, 330), "2026-10-22T02:54:05.123+05:30");
        assert_eq!(iso_with_offset(0, 0), "1970-01-01T00:00:00.000+00:00");
        assert_eq!(
            iso_with_offset(951_782_400_000, 0),
            "2000-02-29T00:00:00.000+00:00"
        );
    }
}
