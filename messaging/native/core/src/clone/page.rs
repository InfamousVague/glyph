//! The choices and progress of a Discord copy, and the archive left to read.
use crate::{calls, text::units, wire};

wire! {
    pub struct CopyChannelResult {pub messages:i64,pub files:i64,pub failed:bool}
    pub struct CopyReportSummary {pub messages:i64,pub files:i64,pub failed:Vec<u32>,pub left:Vec<String>,pub roles:u32}
    pub struct CopyPage {
        pub starting:bool,pub running:bool,pub layout:bool,pub picked:Vec<String>,pub span:String,
        pub first:Option<String>,pub last:Option<String>,pub files:bool,pub threads:bool,pub file_most:i64,
    }
    pub struct CopySelection {
        pub can_start:bool,pub can_read:bool,pub days:u32,pub first:Option<String>,pub last:Option<String>,
        pub picked:Vec<String>,pub files:bool,pub threads:bool,pub file_most:i64,
    }
    pub struct ArchivePageEntry {pub at:i64,pub allow:bool}
    pub struct ArchiveAddition {pub keep:Vec<u32>,pub hidden:u32,pub reorder:bool}
    pub struct CopyPageProgress {pub cancel:bool,pub stopping:bool,pub report:bool,pub hint:String}
}

fn day(input: &str) -> Option<String> {
    let s = units::trim(input);
    let mut bits = s.split('-');
    let year = bits.next()?.parse::<u32>().ok()?;
    let month = bits.next()?.parse::<u32>().ok()?;
    let date = bits.next()?.parse::<u32>().ok()?;
    if year > 275760 || (year, month, date) > (275760, 9, 13) || format!("{year:04}-{month:02}-{date:02}") != s {
        return None;
    }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };
    (date > 0 && date <= days).then(|| s.into())
}

calls! {
    now {
        /// Totals and channels to mention in the report. Closed channels have a line of their own.
        pub fn copy_report_summary(channels:Vec<CopyChannelResult>,unpicked:Vec<String>,hidden:Vec<String>)->CopyReportSummary {
            let mut total=CopyReportSummary{messages:0,files:0,failed:vec![],left:vec![],roles:30};
            for (i,c) in channels.into_iter().enumerate(){
                total.messages=total.messages.saturating_add(c.messages);
                total.files=total.files.saturating_add(c.files);
                if c.failed{total.failed.push(i as u32);}
            }
            if unpicked.len()>hidden.len(){
                let hidden=hidden.into_iter().collect::<std::collections::HashSet<_>>();
                total.left=unpicked.into_iter().filter(|c|!hidden.contains(c)).collect();
            }
            total
        }
        pub fn copy_report_names(names:Vec<String>)->String {
            if names.len()<=6 {names.join(", ")}else{format!("{} +{}",names[..6].join(", "),names.len()-6)}
        }
        /// Strict ISO day. Parsing dates on the device alone accepts the 31st of April.
        pub fn copy_calendar_day(input:&str)->Option<String>{day(input)}
        /// A missing endpoint never turns a bounded copy into a request for all messages.
        pub fn copy_selection(page:CopyPage)->CopySelection {
            let can_read=!page.starting&&!page.running;
            let days=match page.span.as_str(){"week"=>7,"month"=>30,"year"=>365,_=>0};
            let bounded=page.span=="between";
            let first=page.first.as_deref().filter(|_|bounded).and_then(day);
            let last=page.last.as_deref().filter(|_|bounded).and_then(day);
            let can_start=can_read&&page.layout&&!page.picked.is_empty()&&
                (days>0||page.span=="everything"||bounded&&first.is_some()&&last.is_some());
            CopySelection{can_start,can_read,days,first,last,picked:page.picked,files:page.files,threads:page.threads,file_most:page.file_most}
        }
        /// A new server can be selected while the last layout is still being read.
        pub fn copy_layout_current(mounted:bool,asked:i64,current:i64)->bool{mounted&&asked==current}
        /// What to report for a channel and which controls remain.
        pub fn copy_page_progress(over:bool,cancelled:bool,plan:bool,failed:bool,waiting:bool)->CopyPageProgress{
            CopyPageProgress{cancel:!over&&!cancelled,stopping:!over&&cancelled,report:over&&plan,hint:if failed{"error"}else if waiting{"wait"}else{"counts"}.into()}
        }
        pub fn copy_archive_more(index:bool,pages:u32,chunks:u32)->bool{!index||pages<chunks}
        /// The host retains the actual messages. Most pages append without sorting the archive again.
        pub fn copy_archive_add(last:Option<i64>,entries:Vec<ArchivePageEntry>)->ArchiveAddition {
            let keep:Vec<_>=entries.iter().enumerate().rev().filter_map(|(i,e)|e.allow.then_some(i as u32)).collect();
            let reorder=last.zip(keep.first()).is_some_and(|(at,&i)|at<entries[i as usize].at);
            ArchiveAddition{hidden:(entries.len()-keep.len()) as u32,keep,reorder}
        }
        pub fn copy_archive_order(times:Vec<i64>)->Vec<u32>{
            let mut order:Vec<_>=(0..times.len() as u32).collect();
            order.sort_by_key(|&i|std::cmp::Reverse(times[i as usize]));
            order
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn days_and_ranges() {
        assert_eq!(copy_calendar_day(" 2000-02-29 ").as_deref(), Some("2000-02-29"));
        for bad in ["1900-02-29", "2023-04-31", "2024-1-01", "2025-01-00", "2024-01-01T00:00:00Z"] {
            assert!(copy_calendar_day(bad).is_none());
        }
        let page = CopyPage {
            starting: false,
            running: false,
            layout: true,
            picked: vec!["x".into()],
            span: "between".into(),
            first: Some("2024-11-01".into()),
            last: None,
            files: true,
            threads: false,
            file_most: 20,
        };
        assert!(!copy_selection(page).can_start);
    }
    #[test]
    fn overlapping_pages_keep_only_allowed_rows() {
        let row = |at, allow| ArchivePageEntry { at, allow };
        let add = copy_archive_add(Some(4), vec![row(1, true), row(3, false), row(6, true)]);
        assert_eq!(add.keep, [2, 0]);
        assert_eq!(add.hidden, 1);
        assert!(add.reorder);
        assert_eq!(copy_archive_order(vec![8, 4, 6, 1]), [0, 2, 1, 3]);
    }
}
