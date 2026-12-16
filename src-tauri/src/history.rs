use chrono::{DateTime, Datelike, Days, Local, Months, NaiveDate, NaiveDateTime, Timelike};
use rusqlite::{Connection, Result, Row, params};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant};
use traffik_meter::Traffic;

const FLUSH_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Debug, Serialize)]
pub struct Period {
    pub start: NaiveDate,
    pub total: Traffic,
    pub bars: Vec<Traffic>,
    pub applications: BTreeMap<String, Traffic>,
}

impl Period {
    fn new(start: NaiveDate, length: usize) -> Self {
        Self {
            start,
            total: Traffic::default(),
            bars: vec![Traffic::default(); length],
            applications: BTreeMap::new(),
        }
    }

    fn add(&mut self, index: usize, data: Traffic) {
        self.bars[index] += data;
        self.total += data;
    }
}

#[derive(Debug, Serialize)]
pub struct Summary {
    pub now: NaiveDateTime,
    pub today: Period,
    pub week: Period,
    pub month: Period,
}

impl Summary {
    fn new(now: NaiveDateTime) -> Self {
        let today = now.date();
        let monday = today - Days::new(today.weekday().num_days_from_monday().into());
        let first_day = today.with_day(1).expect("every month has a first day");
        let next_month = first_day + Months::new(1);
        let month_length = (next_month - first_day).num_days() as usize;

        Self {
            now,
            today: Period::new(today, 24),
            week: Period::new(monday, 7),
            month: Period::new(first_day, month_length),
        }
    }

    fn add(&mut self, day: NaiveDate, hour: u32, increment: Traffic) {
        if day > self.today.start || hour >= 24 {
            return;
        }
        if day == self.today.start {
            self.today.add(hour as usize, increment);
        }
        if day >= self.week.start {
            self.week
                .add(day.weekday().num_days_from_monday() as usize, increment);
        }
        if day >= self.month.start {
            self.month.add(day.day0() as usize, increment);
        }
    }

    fn add_application(&mut self, day: NaiveDate, name: &str, increment: Traffic) {
        if day > self.today.start {
            return;
        }
        for period in [&mut self.today, &mut self.week, &mut self.month] {
            if day >= period.start {
                *period.applications.entry(name.to_owned()).or_default() += increment;
            }
        }
    }
}

fn read_day_traffic(row: &Row<'_>) -> Result<(NaiveDate, Traffic)> {
    let date: String = row.get(0)?;
    let date = date.parse().map_err(|_| rusqlite::Error::InvalidQuery)?;
    let traffic = Traffic {
        russia: row.get(2)?,
        abroad: row.get(3)?,
        unknown: row.get(4)?,
    };
    Ok((date, traffic))
}

/// Keep a few seconds of increments in memory. The window includes pending
/// increments immediately; only successful transactions clear the buffer.
pub struct History {
    database: Connection,
    pending_hourly: BTreeMap<(NaiveDate, u32), Traffic>,
    pending_applications: BTreeMap<(NaiveDate, String), Traffic>,
    last_flush: Instant,
}

impl History {
    pub fn open(path: &Path) -> Result<Self> {
        let database = Connection::open(path)?;
        database.busy_timeout(Duration::from_millis(500))?;
        database.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE IF NOT EXISTS hourly (
                day TEXT NOT NULL,
                hour INTEGER NOT NULL CHECK (hour BETWEEN 0 AND 23),
                russia INTEGER NOT NULL,
                abroad INTEGER NOT NULL,
                unknown INTEGER NOT NULL,
                PRIMARY KEY (day, hour)
             ) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS daily_applications (
                day TEXT NOT NULL,
                name TEXT NOT NULL,
                russia INTEGER NOT NULL,
                abroad INTEGER NOT NULL,
                unknown INTEGER NOT NULL,
                PRIMARY KEY (day, name)
             ) WITHOUT ROWID;",
        )?;
        Ok(Self {
            database,
            pending_hourly: BTreeMap::new(),
            pending_applications: BTreeMap::new(),
            last_flush: Instant::now(),
        })
    }

    pub fn record(
        &mut self,
        samples: BTreeMap<i64, Traffic>,
        mut applications: BTreeMap<i64, BTreeMap<String, Traffic>>,
    ) -> Result<()> {
        for (timestamp, traffic) in samples {
            let Some(moment) = DateTime::from_timestamp(timestamp, 0) else {
                continue;
            };
            let local = moment.with_timezone(&Local).naive_local();
            self.add(local, traffic);
            for (name, increment) in applications.remove(&timestamp).unwrap_or_default() {
                *self
                    .pending_applications
                    .entry((local.date(), name))
                    .or_default() += increment;
            }
        }
        if self.last_flush.elapsed() >= FLUSH_INTERVAL {
            self.flush()?;
        }
        Ok(())
    }

    fn add(&mut self, local: NaiveDateTime, traffic: Traffic) {
        *self
            .pending_hourly
            .entry((local.date(), local.hour()))
            .or_default() += traffic;
    }

    pub fn flush(&mut self) -> Result<()> {
        if !self.pending_hourly.is_empty() {
            let transaction = self.database.transaction()?;
            for ((date, hour), traffic) in &self.pending_hourly {
                transaction.execute(
                    "INSERT INTO hourly (day, hour, russia, abroad, unknown)
                     VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT(day, hour) DO UPDATE SET
                       russia = russia + excluded.russia,
                       abroad = abroad + excluded.abroad,
                       unknown = unknown + excluded.unknown",
                    params![
                        date.to_string(),
                        hour,
                        traffic.russia,
                        traffic.abroad,
                        traffic.unknown
                    ],
                )?;
            }
            if !self.pending_applications.is_empty() {
                let mut insert = transaction.prepare_cached(
                    "INSERT INTO daily_applications (day, name, russia, abroad, unknown)
                     VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT(day, name) DO UPDATE SET
                       russia = russia + excluded.russia,
                       abroad = abroad + excluded.abroad,
                       unknown = unknown + excluded.unknown",
                )?;
                for ((date, name), traffic) in &self.pending_applications {
                    insert.execute(params![
                        date.to_string(),
                        name,
                        traffic.russia,
                        traffic.abroad,
                        traffic.unknown
                    ])?;
                }
            }
            transaction.commit()?;
            self.pending_hourly.clear();
            self.pending_applications.clear();
        }
        self.last_flush = Instant::now();
        Ok(())
    }

    pub fn summary(&self, now: NaiveDateTime) -> Result<Summary> {
        let mut summary = Summary::new(now);
        let earliest = summary.month.start.min(summary.week.start);
        let range = [&earliest.to_string(), &now.date().to_string()];
        let mut statement = self.database.prepare_cached(
            "SELECT day, hour, russia, abroad, unknown
             FROM hourly WHERE day BETWEEN ?1 AND ?2",
        )?;

        let mut rows = statement.query(range)?;
        while let Some(row) = rows.next()? {
            let (date, traffic) = read_day_traffic(row)?;
            summary.add(date, row.get(1)?, traffic);
        }
        for (&(day, hour), &traffic) in &self.pending_hourly {
            summary.add(day, hour, traffic);
        }
        let mut statement = self.database.prepare_cached(
            "SELECT day, name, russia, abroad, unknown
             FROM daily_applications WHERE day BETWEEN ?1 AND ?2",
        )?;
        let mut rows = statement.query(range)?;
        while let Some(row) = rows.next()? {
            let (date, traffic) = read_day_traffic(row)?;
            let name: String = row.get(1)?;
            summary.add_application(date, &name, traffic);
        }
        for ((day, name), &traffic) in &self.pending_applications {
            summary.add_application(*day, name, traffic);
        }
        Ok(summary)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(date: &str, hour: u32) -> NaiveDateTime {
        date.parse::<NaiveDate>()
            .unwrap()
            .and_hms_opt(hour, 0, 0)
            .unwrap()
    }

    fn traffic(amount: u64) -> Traffic {
        Traffic {
            russia: amount,
            abroad: 2 * amount,
            unknown: 3 * amount,
        }
    }

    fn record_app(history: &mut History, local: NaiveDateTime, name: &str, amount: u64) {
        let timestamp = local
            .and_local_timezone(Local)
            .single()
            .unwrap()
            .timestamp();
        let by_name = [(name.to_owned(), traffic(amount))].into();
        history
            .record(
                [(timestamp, traffic(amount))].into(),
                [(timestamp, by_name)].into(),
            )
            .unwrap();
    }

    #[test]
    fn january_week_includes_previous_december_but_month_does_not() {
        let mut history = History::open(Path::new(":memory:")).unwrap();
        history.add(at("2025-12-28", 23), traffic(100));
        history.add(at("2025-12-29", 10), traffic(3));
        history.add(at("2025-12-31", 23), traffic(4));
        history.add(at("2026-01-01", 0), traffic(5));
        history.flush().unwrap();
        history.add(at("2026-01-02", 9), traffic(6));
        let summary = history.summary(at("2026-01-02", 10)).unwrap();

        assert_eq!(summary.today.total, traffic(6));
        assert_eq!(summary.today.bars[9], traffic(6));
        assert_eq!(summary.week.total, traffic(18));
        assert_eq!(summary.week.bars[0], traffic(3));
        assert_eq!(summary.month.total, traffic(11));
        assert_eq!(summary.month.bars[0], traffic(5));
        assert_eq!(summary.month.bars.len(), 31);
    }

    #[test]
    fn monday_and_midnight_start_new_periods_even_without_new_samples() {
        let mut history = History::open(Path::new(":memory:")).unwrap();
        history.add(at("2024-02-25", 23), traffic(40));
        let summary = history.summary(at("2024-02-26", 0)).unwrap();
        assert_eq!(summary.today.total, Traffic::default());
        assert_eq!(summary.week.total, Traffic::default());
        assert_eq!(summary.month.total, traffic(40));
        assert_eq!(summary.month.bars.len(), 29);
    }

    #[test]
    fn reopening_preserves_totals_and_repeated_flushes_do_not_double_them() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("history.sqlite");
        let now = at("2026-12-16", 10);
        {
            let mut history = History::open(&path).unwrap();
            history.add(now, traffic(1));
            history.flush().unwrap();
            history.add(now, traffic(2));
            assert_eq!(history.summary(now).unwrap().today.total, traffic(3));
            history.flush().unwrap();
            history.flush().unwrap();
        }
        let history = History::open(&path).unwrap();
        let summary = history.summary(now).unwrap();
        assert_eq!(summary.today.total, traffic(3));
        assert_eq!(summary.week.total, traffic(3));
        assert_eq!(summary.month.total, traffic(3));
    }

    #[test]
    fn applications_follow_local_dates_and_merge_with_pending_traffic() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("history.sqlite");
        let now = at("2026-01-02", 10);
        {
            let mut history = History::open(&path).unwrap();
            record_app(&mut history, at("2025-12-28", 10), "old", 100);
            record_app(&mut history, at("2025-12-31", 23), "browser", 1);
            record_app(&mut history, at("2026-01-01", 0), "browser", 2);
            record_app(&mut history, at("2026-01-02", 8), "browser", 3);
            history.flush().unwrap();
            record_app(&mut history, now, "browser", 4);
            record_app(&mut history, now, "Почта", 5);
            record_app(&mut history, at("2026-01-03", 9), "future", 100);
            let summary = history.summary(now).unwrap();
            assert_eq!(summary.today.total, traffic(12));
            assert_eq!(summary.today.applications["browser"], traffic(7));
            assert_eq!(summary.month.applications["browser"], traffic(9));
            assert_eq!(summary.week.applications["browser"], traffic(10));
            assert_eq!(summary.week.applications.len(), 2);
            history.flush().unwrap();
            history.flush().unwrap();
        }
        let history = History::open(&path).unwrap();
        let summary = history.summary(now).unwrap();
        assert_eq!(summary.today.applications["browser"], traffic(7));
        assert_eq!(summary.today.applications["Почта"], traffic(5));
        assert_eq!(summary.week.applications.len(), 2);
    }

    #[test]
    fn older_database_keeps_totals_without_inventing_application_names() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("history.sqlite");
        let now = at("2026-12-16", 10);
        {
            let mut history = History::open(&path).unwrap();
            history.add(now, traffic(5));
            history.flush().unwrap();
            history
                .database
                .execute_batch("DROP TABLE daily_applications")
                .unwrap();
        }
        let mut history = History::open(&path).unwrap();
        assert!(history.summary(now).unwrap().today.applications.is_empty());
        record_app(&mut history, now, "browser", 2);
        history.flush().unwrap();
        let summary = history.summary(now).unwrap();
        assert_eq!(summary.today.total, traffic(7));
        assert_eq!(summary.today.applications["browser"], traffic(2));
    }

    #[test]
    fn failed_application_write_rolls_back_hourly_totals_and_retries_both() {
        let mut history = History::open(Path::new(":memory:")).unwrap();
        let now = at("2026-12-16", 10);
        record_app(&mut history, now, "browser", 4);
        history
            .database
            .execute_batch(
                "CREATE TRIGGER reject_app BEFORE INSERT ON daily_applications
                 BEGIN SELECT RAISE(ABORT, 'write failed'); END;",
            )
            .unwrap();
        assert!(history.flush().is_err());
        let pending = history.summary(now).unwrap();
        assert_eq!(pending.today.total, traffic(4));
        assert_eq!(pending.today.applications["browser"], traffic(4));
        history
            .database
            .execute_batch("DROP TRIGGER reject_app")
            .unwrap();
        history.flush().unwrap();
        let saved = history.summary(now).unwrap();
        assert_eq!(saved.today.total, traffic(4));
        assert_eq!(saved.today.applications["browser"], traffic(4));
    }

    #[test]
    fn failed_writes_retain_increments_until_a_successful_retry() {
        let mut history = History::open(Path::new(":memory:")).unwrap();
        let now = at("2026-12-16", 10);
        history.add(now, traffic(40));
        history
            .database
            .execute_batch("PRAGMA query_only = ON")
            .unwrap();

        assert!(history.flush().is_err());
        assert_eq!(history.summary(now).unwrap().today.total, traffic(40));
        history
            .database
            .execute_batch("PRAGMA query_only = OFF")
            .unwrap();
        history.flush().unwrap();
        assert_eq!(history.summary(now).unwrap().today.total, traffic(40));
    }
}
