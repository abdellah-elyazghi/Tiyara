//! Silent crash loops, from the Application and System event logs.

use crate::win::{self, wide};
use std::collections::BTreeMap;
use windows_sys::Win32::System::EventLog::*;

#[derive(Clone, Debug, PartialEq)]
pub struct Crash {
    pub name: String,
    pub service: bool,
    pub count: usize,
    /// UTC, as written by Windows.
    pub last: String,
    pub detail: String,
}

impl Crash {
    pub fn looping(&self) -> bool {
        self.count >= 3
    }
}

#[derive(Debug, PartialEq)]
struct Event {
    name: String,
    service: bool,
    time: String,
    detail: String,
}

pub fn list(minutes: u32) -> Result<Vec<Crash>, String> {
    let ms = u64::from(minutes) * 60_000;
    let age = format!("TimeCreated[timediff(@SystemTime) <= {ms}]");
    let apps = format!("*[System[((Provider[@Name='.NET Runtime'] and EventID=1026) or (Provider[@Name='Application Error'] and EventID=1000)) and {age}]]");
    let services = format!(
        "*[System[Provider[@Name='Service Control Manager'] and (EventID=7031 or EventID=7034 or EventID=7023 or EventID=7024) and {age}]]"
    );
    let mut events = Vec::new();
    for (log, query) in [("Application", apps), ("System", services)] {
        events.extend(read(log, &query)?.iter().filter_map(|x| parse(x)));
    }
    Ok(summarise(events))
}

struct Evt(EVT_HANDLE);

impl Drop for Evt {
    fn drop(&mut self) {
        unsafe { EvtClose(self.0) };
    }
}

fn read(log: &str, query: &str) -> Result<Vec<String>, String> {
    let (log, query) = (wide(log), wide(query));
    let set = unsafe { EvtQuery(0, log.as_ptr(), query.as_ptr(), EvtQueryChannelPath | EvtQueryReverseDirection) };
    if set == 0 {
        let code = unsafe { windows_sys::Win32::Foundation::GetLastError() };
        return if code == 0 { Ok(Vec::new()) } else { Err(win::error_text(code)) };
    }
    let set = Evt(set);
    let mut out = Vec::new();
    let mut buf = vec![0u16; 32 * 1024];
    while out.len() < 500 {
        let mut handles = [0; 32];
        let mut count = 0;
        if unsafe { EvtNext(set.0, 32, handles.as_mut_ptr(), 2000, 0, &mut count) } == 0 || count == 0 {
            break;
        }
        for h in handles.iter().take(count as usize).map(|h| Evt(*h)) {
            let render = |b: &mut Vec<u16>| {
                let (mut used, mut props) = (0u32, 0);
                let ok =
                    unsafe { EvtRender(0, h.0, EvtRenderEventXml, (b.len() * 2) as u32, b.as_mut_ptr().cast(), &mut used, &mut props) };
                (ok, used)
            };
            let (mut ok, mut used) = render(&mut buf);
            if ok == 0 && (used as usize) > buf.len() * 2 {
                buf.resize(used as usize / 2 + 1, 0);
                (ok, used) = render(&mut buf);
            }
            if ok != 0 {
                let len = (used as usize / 2).min(buf.len());
                out.push(String::from_utf16_lossy(&buf[..len]).trim_end_matches('\0').to_owned());
            }
        }
    }
    Ok(out)
}

fn between<'a>(text: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let from = text.find(open)? + open.len();
    let len = text[from..].find(close)?;
    Some(&text[from..from + len])
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

/// Attribute values may be written with either kind of quote.
fn attribute(xml: &str, name: &str) -> Option<String> {
    ['\'', '"'].iter().find_map(|q| between(xml, &format!("{name}={q}"), &q.to_string())).map(unescape)
}

fn parse(xml: &str) -> Option<Event> {
    let provider = attribute(xml, "Provider Name")?;
    let time = attribute(xml, "SystemTime")?;
    let data: Vec<String> = xml.split("<Data").skip(1).filter_map(|d| between(d, ">", "</Data>").map(unescape)).collect();
    let first = data.first()?;
    let id = between(xml, "<EventID", "</EventID>").and_then(|s| s.split('>').nth(1)).unwrap_or("");
    let (name, service, detail) = match provider.as_str() {
        ".NET Runtime" => {
            let name = first.lines().find_map(|l| l.trim().strip_prefix("Application: "))?.trim();
            let why = first.lines().find(|l| l.contains("Exception Info")).unwrap_or("");
            (name.to_owned(), false, why.trim().to_owned())
        }
        "Service Control Manager" => (first.clone(), true, format!("Event {id} {}", data[1..].join(" "))),
        _ => {
            let module = data.get(3).cloned().unwrap_or_default();
            let code = data.get(6).cloned().unwrap_or_default();
            (first.clone(), false, format!("{module} 0x{}", code.trim_start_matches("0x")))
        }
    };
    let detail: String = detail.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(300).collect();
    Some(Event { name, service, time, detail })
}

fn summarise(mut events: Vec<Event>) -> Vec<Crash> {
    events.sort_by(|a, b| a.time.cmp(&b.time));
    let mut map: BTreeMap<(String, bool), Crash> = BTreeMap::new();
    for e in events {
        let c = map.entry((e.name.to_lowercase(), e.service)).or_insert_with(|| Crash {
            name: e.name.clone(),
            service: e.service,
            count: 0,
            last: String::new(),
            detail: String::new(),
        });
        // One .NET crash is logged twice, a moment apart: count it once.
        let same = c.count > 0 && seconds(&e.time) - seconds(&c.last) < 3.0;
        if !same {
            c.count += 1;
        }
        c.last = e.time;
        if !e.detail.is_empty() {
            c.detail = e.detail;
        }
    }
    let mut out: Vec<Crash> = map.into_values().collect();
    out.sort_by(|a, b| b.count.cmp(&a.count).then(b.last.cmp(&a.last)));
    out
}

/// Seconds on a scale that only serves to compare close times.
fn seconds(time: &str) -> f64 {
    let day: f64 = time.get(8..10).and_then(|d| d.parse().ok()).unwrap_or(0.0);
    let clock = time.split('T').nth(1).unwrap_or("").trim_end_matches('Z');
    let t = clock.split(':').fold(0.0, |s, p| s * 60.0 + p.parse::<f64>().unwrap_or(0.0));
    day * 86400.0 + t
}

#[cfg(test)]
mod tests {
    use super::*;

    fn xml(provider: &str, id: u32, time: &str, data: &[&str]) -> String {
        let d: String = data.iter().map(|x| format!("<Data Name='p'>{x}</Data>")).collect();
        format!("<Event><System><Provider Name='{provider}' Guid='{{x}}'/><EventID Qualifiers='0'>{id}</EventID><TimeCreated SystemTime='{time}'/></System><EventData>{d}</EventData></Event>")
    }

    #[test]
    fn counts_real_crashes_once() {
        let app = |t: &str| xml("Application Error", 1000, t, &["api.exe", "1.0", "x", "KERNELBASE.dll", "10", "y", "e0434352"]);
        let net = |t: &str| {
            xml(".NET Runtime", 1026, t, &["Application: api.exe\nFramework\nException Info: System.IO.IOException: &lt;port&gt; busy"])
        };
        let events = [
            net("2026-12-26T10:00:00.1000000Z"),
            app("2026-12-26T10:00:00.9000000Z"),
            net("2026-12-26T10:01:00.1000000Z"),
            app("2026-12-26T10:01:01.0000000Z"),
            app("2026-12-26T10:02:00.0000000Z"),
            xml("Service Control Manager", 7034, "2026-12-26T10:05:00.0Z", &["OracleServiceXE", "1"]),
        ];
        let c = summarise(events.iter().filter_map(|x| parse(x)).collect());
        assert_eq!((c[0].name.as_str(), c[0].count, c[0].looping()), ("api.exe", 3, true));
        assert_eq!((c[1].name.as_str(), c[1].service, c[1].looping()), ("OracleServiceXE", true, false));
        assert!(parse(&events[0]).unwrap().detail.contains("<port> busy"));
        assert_eq!(c[0].detail, "KERNELBASE.dll 0xe0434352");
    }
}
