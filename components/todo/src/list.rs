//! The task list. Tasks keep the order the user gave them. Each is due today, within the
//! coming week or later, which is how both apps group them, and is done or not. Done tasks
//! stay until the day after, so a finish can still be seen and taken back.

use crate::date::Day;

/// Tasks in one list. More are refused, so the saved data stays small.
pub const MAX_TASKS: usize = 64;
/// Characters in a title. Longer ones are cut.
pub const MAX_TITLE: usize = 24;
/// Days that count as this week, today included.
pub const WEEK_DAYS: i64 = 7;

/// When a task is due, as the apps group it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Bucket {
    /// Due today or earlier.
    Today,
    /// Due in the next six days.
    Week,
    /// Due later than that, or with no date.
    Later,
}

impl Bucket {
    pub const ALL: [Bucket; 3] = [Bucket::Today, Bucket::Week, Bucket::Later];

    pub fn label(self) -> &'static str {
        match self {
            Bucket::Today => "TODAY",
            Bucket::Week => "WEEK",
            Bucket::Later => "LATER",
        }
    }

    /// The due date a task moved into this bucket gets: today, the last day of the week,
    /// or none.
    pub fn due(self, today: Day) -> Option<Day> {
        match self {
            Bucket::Today => Some(today),
            Bucket::Week => Some(today + WEEK_DAYS - 1),
            Bucket::Later => None,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Task {
    /// Unique within its list and never reused by it.
    pub id: u32,
    pub title: String,
    pub due: Option<Day>,
    /// The day it was finished.
    pub done: Option<Day>,
}

impl Task {
    pub fn bucket(&self, today: Day) -> Bucket {
        match self.due {
            Some(d) if d <= today => Bucket::Today,
            Some(d) if d < today + WEEK_DAYS => Bucket::Week,
            _ => Bucket::Later,
        }
    }

    /// Due before today and not done.
    pub fn overdue(&self, today: Day) -> bool {
        self.done.is_none() && self.due.is_some_and(|d| d < today)
    }
}

/// Keeps what can be typed and drawn: printable ASCII, single spaces, at most
/// `MAX_TITLE` characters, in capitals as the font draws them.
pub fn clean_title(title: &str) -> String {
    let mut out = String::new();
    for ch in title.chars() {
        let ch = ch.to_ascii_uppercase();
        if ch == ' ' {
            if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
        } else if ch.is_ascii_graphic() {
            out.push(ch);
        }
        if out.len() == MAX_TITLE {
            break;
        }
    }
    out.trim_end().to_string()
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct List {
    tasks: Vec<Task>,
    next_id: u32,
}

impl List {
    /// The list a first run starts with, which shows how to use the app.
    pub fn welcome(today: Day) -> Self {
        let mut list = List::default();
        list.add("Press to finish", Bucket::Today, today);
        list.add("Drag to move", Bucket::Today, today);
        list.add("Press + to add", Bucket::Week, today);
        list.add("Someday", Bucket::Later, today);
        list
    }

    pub fn tasks(&self) -> &[Task] {
        &self.tasks
    }

    pub fn get(&self, id: u32) -> Option<&Task> {
        self.tasks.iter().find(|t| t.id == id)
    }

    /// The tasks in `bucket`, in the user's order.
    pub fn in_bucket(&self, bucket: Bucket, today: Day) -> impl Iterator<Item = &Task> {
        self.tasks.iter().filter(move |t| t.bucket(today) == bucket)
    }

    /// Adds a task at the end of `bucket`. Returns its id, or nothing if the title is empty
    /// once cleaned or the list is full.
    pub fn add(&mut self, title: &str, bucket: Bucket, today: Day) -> Option<u32> {
        let title = clean_title(title);
        if title.is_empty() || self.tasks.len() >= MAX_TASKS {
            return None;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.tasks.push(Task {
            id,
            title,
            due: bucket.due(today),
            done: None,
        });
        Some(id)
    }

    /// Marks a task done today, or not done. Returns whether anything changed.
    pub fn set_done(&mut self, id: u32, done: bool, today: Day) -> bool {
        let Some(t) = self.tasks.iter_mut().find(|t| t.id == id) else {
            return false;
        };
        let was = t.done.is_some();
        t.done = done.then_some(today);
        was != done
    }

    pub fn toggle(&mut self, id: u32, today: Day) -> bool {
        let done = self.get(id).is_some_and(|t| t.done.is_none());
        self.set_done(id, done, today)
    }

    /// Puts a task at `index` among the tasks of `bucket`, or at its end. A task moved
    /// into another bucket takes that bucket's due date; one moved within its bucket keeps
    /// its date. Returns whether anything changed.
    pub fn move_to(&mut self, id: u32, bucket: Bucket, index: usize, today: Day) -> bool {
        let Some(from) = self.tasks.iter().position(|t| t.id == id) else {
            return false;
        };
        let before = self.clone();
        let mut task = self.tasks.remove(from);
        if task.bucket(today) != bucket {
            task.due = bucket.due(today);
        }
        // Where the index-th task of the bucket is now, or just after its last one.
        let mut seen = 0;
        let mut at = None;
        let mut after_last = None;
        for (i, t) in self.tasks.iter().enumerate() {
            if t.bucket(today) == bucket {
                if seen == index {
                    at = Some(i);
                    break;
                }
                seen += 1;
                after_last = Some(i + 1);
            }
        }
        let at = at.or(after_last).unwrap_or(self.tasks.len());
        self.tasks.insert(at, task);
        *self != before
    }

    /// Gives a task a new due date, keeping its place. Returns whether anything changed.
    pub fn set_due(&mut self, id: u32, due: Option<Day>) -> bool {
        let Some(t) = self.tasks.iter_mut().find(|t| t.id == id) else {
            return false;
        };
        let changed = t.due != due;
        t.due = due;
        changed
    }

    /// Drops tasks finished before today. Returns whether any went.
    pub fn purge(&mut self, today: Day) -> bool {
        let n = self.tasks.len();
        self.tasks.retain(|t| t.done.is_none_or(|d| d >= today));
        self.tasks.len() != n
    }

    /// The list as text: a header, then one task per line as id, due day, done day and
    /// title, with `-` for a day that is not set.
    pub fn encode(&self) -> Vec<u8> {
        let day = |d: Option<Day>| d.map_or("-".to_string(), |d| d.to_string());
        let mut out = format!("todo 1\nnext {}\n", self.next_id);
        for t in &self.tasks {
            out += &format!("{} {} {} {}\n", t.id, day(t.due), day(t.done), t.title);
        }
        out.into_bytes()
    }

    /// Reads what `encode` wrote. Anything else, or a list that breaks the rules above,
    /// gives nothing.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(bytes).ok()?;
        let mut lines = text.lines();
        if lines.next()? != "todo 1" {
            return None;
        }
        let next_id = lines.next()?.strip_prefix("next ")?.parse().ok()?;
        let day = |s: &str| match s {
            "-" => Some(None),
            s => s.parse::<Day>().ok().map(Some),
        };
        let mut tasks: Vec<Task> = vec![];
        for line in lines {
            let mut parts = line.splitn(4, ' ');
            let id: u32 = parts.next()?.parse().ok()?;
            let due = day(parts.next()?)?;
            let done = day(parts.next()?)?;
            let title = parts.next()?;
            if id >= next_id
                || tasks.iter().any(|t| t.id == id)
                || clean_title(title) != title
                || title.is_empty()
                || tasks.len() == MAX_TASKS
            {
                return None;
            }
            tasks.push(Task {
                id,
                title: title.to_string(),
                due,
                done,
            });
        }
        Some(List { tasks, next_id })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TODAY: Day = 20_808;

    fn titles(list: &List, b: Bucket) -> Vec<&str> {
        list.in_bucket(b, TODAY).map(|t| t.title.as_str()).collect()
    }

    #[test]
    fn tasks_fall_into_buckets_by_their_due_day() {
        let task = |due| Task {
            id: 0,
            title: "X".into(),
            due,
            done: None,
        };
        assert_eq!(task(Some(TODAY - 3)).bucket(TODAY), Bucket::Today);
        assert!(task(Some(TODAY - 3)).overdue(TODAY));
        assert!(!task(Some(TODAY)).overdue(TODAY));
        assert_eq!(task(Some(TODAY + 1)).bucket(TODAY), Bucket::Week);
        assert_eq!(task(Some(TODAY + 6)).bucket(TODAY), Bucket::Week);
        assert_eq!(task(Some(TODAY + 7)).bucket(TODAY), Bucket::Later);
        assert_eq!(task(None).bucket(TODAY), Bucket::Later);
        // A task due on the last day of the week comes into today on that day.
        assert_eq!(
            task(Bucket::Week.due(TODAY)).bucket(TODAY + 6),
            Bucket::Today
        );
    }

    #[test]
    fn titles_are_cleaned_and_empty_ones_refused() {
        assert_eq!(clean_title("  buy   milk\t"), "BUY MILK");
        assert_eq!(clean_title("日本語x"), "X");
        assert_eq!(clean_title(&"a".repeat(40)).len(), MAX_TITLE);
        let mut list = List::default();
        assert_eq!(list.add("   ", Bucket::Today, TODAY), None);
        for i in 0..MAX_TASKS {
            assert!(list.add(&format!("T{i}"), Bucket::Today, TODAY).is_some());
        }
        assert_eq!(list.add("ONE MORE", Bucket::Today, TODAY), None);
    }

    #[test]
    fn moving_reorders_within_a_bucket_and_redates_across_buckets() {
        let mut list = List::default();
        let a = list.add("A", Bucket::Today, TODAY).unwrap();
        let b = list.add("B", Bucket::Week, TODAY).unwrap();
        let c = list.add("C", Bucket::Today, TODAY).unwrap();
        assert!(list.move_to(c, Bucket::Today, 0, TODAY));
        assert_eq!(titles(&list, Bucket::Today), ["C", "A"]);
        assert!(!list.move_to(c, Bucket::Today, 0, TODAY), "no change");
        assert!(list.move_to(a, Bucket::Week, 9, TODAY));
        assert_eq!(titles(&list, Bucket::Week), ["B", "A"]);
        assert_eq!(list.get(a).unwrap().due, Some(TODAY + 6));
        assert!(list.move_to(b, Bucket::Later, 0, TODAY));
        assert_eq!(list.get(b).unwrap().due, None);
        // A task kept in its bucket keeps its own date.
        let d = list.add("D", Bucket::Week, TODAY).unwrap();
        list.tasks.iter_mut().find(|t| t.id == d).unwrap().due = Some(TODAY + 2);
        list.move_to(d, Bucket::Week, 0, TODAY);
        assert_eq!(list.get(d).unwrap().due, Some(TODAY + 2));
        assert_eq!(titles(&list, Bucket::Week), ["D", "A"]);
        // An overdue task is brought to today by its date, not by its bucket.
        assert!(list.set_due(d, Some(TODAY - 2)));
        assert!(list.get(d).unwrap().overdue(TODAY));
        assert!(list.set_due(d, Some(TODAY)));
        assert!(!list.set_due(d, Some(TODAY)));
        assert!(!list.get(d).unwrap().overdue(TODAY));
    }

    #[test]
    fn done_tasks_stay_until_the_next_day() {
        let mut list = List::welcome(TODAY);
        let id = list.tasks()[0].id;
        assert!(list.toggle(id, TODAY));
        assert_eq!(list.get(id).unwrap().done, Some(TODAY));
        assert!(!list.purge(TODAY));
        assert!(list.toggle(id, TODAY), "taken back");
        assert!(list.toggle(id, TODAY));
        assert!(list.purge(TODAY + 1));
        assert!(list.get(id).is_none());
    }

    #[test]
    fn a_list_survives_encoding_and_bad_data_is_refused() {
        let mut list = List::welcome(TODAY);
        list.toggle(1, TODAY);
        let bytes = list.encode();
        assert_eq!(List::decode(&bytes), Some(list.clone()));
        // New ids continue past the old ones.
        let mut again = List::decode(&bytes).unwrap();
        let id = again.add("NEXT", Bucket::Later, TODAY).unwrap();
        assert!(list.tasks().iter().all(|t| t.id < id));

        for bad in [
            "",
            "todo 2\nnext 1\n",
            "todo 1\nnext 1\n0 - - \n",
            "todo 1\nnext 1\n1 - - LATE ID\n",
            "todo 1\nnext 2\n0 - - A\n0 - - B\n",
            "todo 1\nnext 1\n0 x - A\n",
            "todo 1\nnext 1\n0 - - lower\n",
        ] {
            assert_eq!(List::decode(bad.as_bytes()), None, "{bad:?}");
        }
        assert!(List::decode(b"todo 1\nnext 0\n").is_some());
    }
}
