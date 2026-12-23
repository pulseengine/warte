//! Absolute times on dashboard pages (#276): the server writes UTC inside a
//! `<time datetime="…Z" data-f="…">` element, and the page's script rewrites
//! the text to the viewer's local time, keeping UTC in the title. Without the
//! script (templates/dashboard.html) the UTC text stays. API, logs, alerts and the CLI stay UTC.

/// How a time is shown: the same shape in UTC and in local time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fmt {
    /// 2026-12-11 06:11
    DateTime,
    /// 2026-12-11 06:11:42
    DateTimeSecs,
    /// 06:11
    Time,
    /// 11 Dec 06:11
    DayMonth,
}

impl Fmt {
    fn pattern(self) -> &'static str {
        match self {
            Fmt::DateTime => "%Y-%m-%d %H:%M UTC",
            Fmt::DateTimeSecs => "%Y-%m-%d %H:%M:%S UTC",
            Fmt::Time => "%H:%M UTC",
            Fmt::DayMonth => "%-d %b %H:%M UTC",
        }
    }

    fn code(self) -> &'static str {
        match self {
            Fmt::DateTime => "dt",
            Fmt::DateTimeSecs => "dts",
            Fmt::Time => "hm",
            Fmt::DayMonth => "dm",
        }
    }
}

/// The UTC text, e.g. "2026-12-11 06:11 UTC"; empty for an impossible time.
pub fn utc(t: i64, f: Fmt) -> String {
    chrono::DateTime::from_timestamp(t, 0)
        .map(|d| d.format(f.pattern()).to_string())
        .unwrap_or_default()
}

/// `<time datetime="2026-12-11T06:11:00Z" data-f="dt">2026-12-11 06:11 UTC</time>`;
/// empty for an impossible time. The text holds only digits, letters, `-`,
/// `:` and spaces, so it needs no escaping.
pub fn html(t: i64, f: Fmt) -> String {
    match chrono::DateTime::from_timestamp(t, 0) {
        Some(d) => format!(
            r#"<time datetime="{}" data-f="{}">{}</time>"#,
            d.format("%Y-%m-%dT%H:%M:%SZ"),
            f.code(),
            d.format(f.pattern())
        ),
        None => String::new(),
    }
}

/// "3 h ago (<time …>)": [`crate::decisions::ago_s`] as HTML.
pub fn ago_html(t: i64, now_s: i64) -> String {
    format!(
        "{} ({})",
        crate::decisions::rel_ago(t, now_s),
        html(t, Fmt::DateTime)
    )
}

/// [`ago_html`] for an RFC 3339 time, or the escaped text when it does not
/// parse.
pub fn ago_html_ts(ts: &str, now_s: i64) -> String {
    match chrono::DateTime::parse_from_rfc3339(ts) {
        Ok(t) => ago_html(t.timestamp(), now_s),
        Err(_) => crate::dashboard::fleet::esc(ts),
    }
}

/// [`html`] for an RFC 3339 time, or the escaped text when it does not parse.
pub fn html_ts(ts: &str, f: Fmt) -> String {
    match chrono::DateTime::parse_from_rfc3339(ts) {
        Ok(t) => html(t.timestamp(), f),
        Err(_) => crate::dashboard::fleet::esc(ts),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_element_carries_utc_in_both_attribute_and_fallback_text() {
        let t = 1_796_969_460; // 2026-12-11 06:11:00 UTC
        assert_eq!(
            html(t, Fmt::DateTime),
            r#"<time datetime="2026-12-11T06:11:00Z" data-f="dt">2026-12-11 06:11 UTC</time>"#
        );
        assert!(html(t, Fmt::Time).ends_with(r#"data-f="hm">06:11 UTC</time>"#));
        assert!(html(t, Fmt::DayMonth).ends_with(">11 Dec 06:11 UTC</time>"));
        assert!(html(t, Fmt::DateTimeSecs).ends_with(">2026-12-11 06:11:00 UTC</time>"));
        assert_eq!(html(i64::MAX, Fmt::DateTime), "");
        assert_eq!(
            ago_html(t, t + 31 * 60),
            format!("31 min ago ({})", html(t, Fmt::DateTime))
        );
        assert_eq!(ago_html_ts("<b>", t), "&lt;b&gt;");
    }

    // #276: each signed-in view that prints an absolute time marks it up
    #[test]
    fn the_canary_and_flaky_views_mark_their_times_up() {
        let t = 1_796_969_460;
        let mark = r#"<time datetime="2026-12-11T06:11:00Z" data-f="dt">"#;
        let r = crate::canary::Report {
            at: t,
            every_s: 60,
            names: vec!["example.org".into()],
            resolvers: vec!["192.0.2.1".into()],
            report_after: 3,
            checks: vec![crate::canary::Check {
                name: "example.org".into(),
                resolver: "192.0.2.1".into(),
                outcome: crate::canary::Outcome::TimedOut,
                ms: 0,
                failing_rounds: 1,
                failing_since: Some(t),
            }],
        };
        let p = crate::canary::panel(Some(&r));
        assert_eq!(p.matches(mark).count(), 2, "{p}");
        let c = crate::routing::flaky::Counts {
            jobs: vec![crate::routing::flaky::JobCount {
                repo: "app".into(),
                workflow: "ci".into(),
                job: "test".into(),
                flips: 3,
                runs: 10,
                flip_runs: vec![1],
                last: t,
            }],
            infra: Default::default(),
        };
        let f = crate::routing::flaky::table(&c, &Default::default(), "example-org", 0);
        assert!(f.contains(mark), "{f}");
    }
}
