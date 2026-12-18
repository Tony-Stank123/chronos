//! Small instant answers: colours, number bases, dates, system facts and emoji.

use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::{GetLocalTime, GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX};

use crate::commands::calc::Answer;
use crate::{search::index, util};

fn answer(value: impl Into<String>, detail: impl Into<String>) -> Answer {
    Answer { value: value.into(), detail: detail.into() }
}

// ---------------------------------------------------------------- colours

/// "#4f8cff", "#fa0" or "rgb(79, 140, 255)" as 0xRRGGBB.
pub fn parse_colour(text: &str) -> Option<u32> {
    let t = text.trim().to_ascii_lowercase();
    if let Some(h) = t.strip_prefix('#') {
        if !h.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        return match h.len() {
            3 => {
                let d: Vec<u32> = h.chars().filter_map(|c| c.to_digit(16)).collect();
                Some((d[0] * 17) << 16 | (d[1] * 17) << 8 | (d[2] * 17))
            }
            6 => u32::from_str_radix(h, 16).ok(),
            _ => None,
        };
    }
    let body = t.strip_prefix("rgb(")?.strip_suffix(')')?;
    let p: Vec<u32> = body.split(',').filter_map(|s| s.trim().parse().ok()).collect();
    (p.len() == 3 && p.iter().all(|&v| v < 256)).then(|| p[0] << 16 | p[1] << 8 | p[2])
}

pub fn colour_formats(rgb: u32) -> [(String, &'static str); 3] {
    let (r, g, b) = ((rgb >> 16) & 255, (rgb >> 8) & 255, rgb & 255);
    let (rf, gf, bf) = (r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0);
    let (max, min) = (rf.max(gf).max(bf), rf.min(gf).min(bf));
    let l = (max + min) / 2.0;
    let d = max - min;
    let s = if d == 0.0 { 0.0 } else { d / (1.0 - (2.0 * l - 1.0).abs()) };
    let h = if d == 0.0 {
        0.0
    } else if max == rf {
        60.0 * (((gf - bf) / d).rem_euclid(6.0))
    } else if max == gf {
        60.0 * ((bf - rf) / d + 2.0)
    } else {
        60.0 * ((rf - gf) / d + 4.0)
    };
    [
        (format!("#{rgb:06X}"), "Hex"),
        (format!("rgb({r}, {g}, {b})"), "RGB"),
        (format!("hsl({:.0}, {:.0}%, {:.0}%)", h, s * 100.0, l * 100.0), "HSL"),
    ]
}

// ---------------------------------------------------------------- number bases

/// "255 in hex", "0xff to decimal", "0b1010", "1010 binary to decimal"
pub fn base(text: &str) -> Option<Answer> {
    let t = text.trim().to_ascii_lowercase();
    let w: Vec<&str> = t.split_whitespace().filter(|w| !matches!(*w, "to" | "in" | "as" | "into")).collect();
    let first = *w.first()?;
    let (mut value, prefixed) = if let Some(h) = first.strip_prefix("0x") {
        (u64::from_str_radix(h, 16).ok(), true)
    } else if let Some(b) = first.strip_prefix("0b") {
        (u64::from_str_radix(b, 2).ok(), true)
    } else {
        (first.parse::<u64>().ok(), false)
    };
    let radix = |name: &str| match name {
        "hex" | "hexadecimal" => Some(16),
        "binary" | "bin" => Some(2),
        "octal" | "oct" => Some(8),
        "decimal" | "dec" => Some(10),
        _ => None,
    };
    let target = match w.as_slice() {
        [_] if prefixed => 10,
        [_, to] => radix(to)?,
        [digits, from, to] => {
            value = u64::from_str_radix(digits, radix(from)?).ok();
            radix(to)?
        }
        _ => return None,
    };
    let v = value?;
    let (out, name) = match target {
        16 => (format!("0x{v:X}"), "hexadecimal"),
        2 => (format!("0b{v:b}"), "binary"),
        8 => (format!("0o{v:o}"), "octal"),
        _ => (v.to_string(), "decimal"),
    };
    Some(answer(out, format!("{first} in {name}")))
}

// ---------------------------------------------------------------- dates

/// Days since 1970-01-01 for a calendar date.
pub fn civil_days(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
const WEEKDAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

fn weekday(days: i64) -> &'static str {
    WEEKDAYS[(days + 4).rem_euclid(7) as usize]
}

fn days_in(y: i64, m: u32) -> u32 {
    (civil_days(if m == 12 { y + 1 } else { y }, if m == 12 { 1 } else { m + 1 }, 1) - civil_days(y, m, 1)) as u32
}

/// A spoken date relative to `today`; `future` picks the next or previous occurrence
/// when no year is given.
pub fn parse_date(words: &[&str], today: (i64, u32, u32), future: bool) -> Option<(i64, u32, u32)> {
    let joined = words.join(" ");
    let named = match joined.as_str() {
        "christmas" | "xmas" => Some((12, 25)),
        "new year" | "new years" | "new year's" => Some((1, 1)),
        "halloween" => Some((10, 31)),
        "valentines" | "valentine's day" | "valentines day" => Some((2, 14)),
        _ => None,
    };
    let (month, day, year) = if let Some((m, d)) = named {
        (m, d, None)
    } else if words.len() == 1 && words[0].len() == 10 && words[0].as_bytes()[4] == b'-' {
        let p: Vec<&str> = words[0].split('-').collect();
        (p.get(1)?.parse().ok()?, p.get(2)?.parse().ok()?, Some(p[0].parse().ok()?))
    } else {
        let mut month = None;
        let mut day = None;
        let mut year = None;
        for w in words {
            let digits = w.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == ',');
            if let Some(i) = MONTHS.iter().position(|m| w.starts_with(m)) {
                month = Some(i as u32 + 1);
            } else if let Ok(n) = digits.parse::<i64>() {
                if n > 31 {
                    year = Some(n);
                } else {
                    day = Some(n as u32);
                }
            } else if !matches!(*w, "of" | "the") {
                return None;
            }
        }
        (month?, day.unwrap_or(1), year)
    };
    if !(1..=12).contains(&month) {
        return None;
    }
    let y = match year {
        Some(y) => y,
        None => {
            let now = civil_days(today.0, today.1, today.2);
            let this = civil_days(today.0, month, day);
            if future && this < now {
                today.0 + 1
            } else if !future && this > now {
                today.0 - 1
            } else {
                today.0
            }
        }
    };
    (day >= 1 && day <= days_in(y, month)).then_some((y, month, day))
}

fn today() -> (i64, u32, u32) {
    let t = unsafe { GetLocalTime() };
    (t.wYear as i64, t.wMonth as u32, t.wDay as u32)
}

pub fn date(text: &str) -> Option<Answer> {
    let t = text.trim().trim_end_matches('?').to_ascii_lowercase();
    let (rest, future) = ["days until ", "days till ", "days to ", "how many days until "]
        .iter()
        .find_map(|p| t.strip_prefix(p).map(|r| (r, true)))
        .or_else(|| ["days since ", "how many days since "].iter().find_map(|p| t.strip_prefix(p).map(|r| (r, false))))?;
    let words: Vec<&str> = rest.split_whitespace().collect();
    let now = today();
    let (y, m, d) = parse_date(&words, now, future)?;
    let target = civil_days(y, m, d);
    let diff = (target - civil_days(now.0, now.1, now.2)).abs();
    let unit = if diff == 1 { "day" } else { "days" };
    let month = MONTHS[m as usize - 1];
    let month = format!("{}{}", month[..1].to_uppercase(), &month[1..]);
    Some(answer(format!("{diff} {unit}"), format!("{} {} {d} {month} {y}", if future { "Until" } else { "Since" }, weekday(target))))
}

// ---------------------------------------------------------------- system facts

/// Turns a question into the short form the answers understand:
/// "what's 15% of 80?" → "15% of 80", "how much battery do I have" → "battery".
pub fn question(text: &str) -> Option<String> {
    let mut t = text.trim().trim_end_matches(['?', '.', '!']).trim().to_ascii_lowercase();
    let before = t.clone();
    for p in [
        "what's ",
        "whats ",
        "what is ",
        "what are ",
        "how much is ",
        "how many is ",
        "calculate ",
        "compute ",
        "convert ",
        "tell me ",
        "show me ",
        "check ",
        "how much ",
        "how many ",
        "what ",
        "how ",
    ] {
        if let Some(r) = t.strip_prefix(p) {
            t = r.trim().to_string();
            break;
        }
    }
    let has = |w: &str| t.split_whitespace().any(|x| x == w) || t.contains(w);
    let fact = if has("battery") || has("charge") {
        Some("battery")
    } else if has("disk") || has("storage") || has("free space") {
        Some("disk space")
    } else if has("ram") || has("memory") {
        Some("memory")
    } else if has("uptime") || t.contains("since restart") || t.contains("been on") {
        Some("uptime")
    } else if t == "time" || t == "the time" || t == "time is it" || t == "time now" || t == "current time" || t == "is the time" {
        Some("time")
    } else if matches!(
        t.as_str(),
        "date" | "the date" | "today" | "today's date" | "todays date" | "day is it" | "day is today" | "is the date"
    ) || before == "what day is it"
    {
        Some("date")
    } else {
        None
    };
    if let Some(f) = fact {
        return Some(f.to_string());
    }
    (t != before).then_some(t.trim_start_matches("the ").to_string())
}

pub fn system(text: &str) -> Vec<Answer> {
    match text.trim().to_ascii_lowercase().as_str() {
        "time" | "current time" | "time now" => {
            let t = unsafe { GetLocalTime() };
            let (h, m) = (t.wHour, t.wMinute);
            let twelve = if h % 12 == 0 { 12 } else { h % 12 };
            vec![answer(format!("{h:02}:{m:02}"), format!("{twelve}:{m:02} {}", if h < 12 { "am" } else { "pm" }))]
        }
        "date" | "today" | "today's date" | "todays date" => {
            let (y, m, d) = today();
            let month = MONTHS[m as usize - 1];
            let month = format!("{}{}", month[..1].to_uppercase(), &month[1..]);
            vec![answer(format!("{} {d} {month} {y}", weekday(civil_days(y, m, d))), format!("{y}-{m:02}-{d:02}"))]
        }
        "battery" | "battery level" | "power" => {
            let mut s = SYSTEM_POWER_STATUS::default();
            if unsafe { GetSystemPowerStatus(&mut s) }.is_err() || s.BatteryLifePercent > 100 {
                return vec![answer("No battery", "This computer runs on mains power")];
            }
            let mut detail = if s.ACLineStatus == 1 { "Plugged in".to_string() } else { "On battery".to_string() };
            if s.ACLineStatus != 1 && s.BatteryLifeTime != u32::MAX {
                detail.push_str(&format!(", about {} h {} min left", s.BatteryLifeTime / 3600, s.BatteryLifeTime % 3600 / 60));
            }
            vec![answer(format!("{}%", s.BatteryLifePercent), detail)]
        }
        "memory" | "ram" | "ram usage" | "memory usage" => {
            let mut m = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
            if unsafe { GlobalMemoryStatusEx(&mut m) }.is_err() {
                return Vec::new();
            }
            vec![answer(
                format!("{} free", util::human_size(m.ullAvailPhys)),
                format!("{}% of {} in use", m.dwMemoryLoad, util::human_size(m.ullTotalPhys)),
            )]
        }
        "disk" | "disk space" | "storage" | "free space" => index::fixed_drives()
            .iter()
            .filter_map(|d| {
                let w = util::wide_path(d);
                let (mut free, mut total) = (0u64, 0u64);
                unsafe { GetDiskFreeSpaceExW(util::pcw(&w), Some(&mut free), Some(&mut total), None) }.ok()?;
                Some(answer(
                    format!("{} free", util::human_size(free)),
                    format!("{} of {}", d.to_string_lossy().trim_end_matches('\\'), util::human_size(total)),
                ))
            })
            .collect(),
        "uptime" => {
            let s = unsafe { GetTickCount64() } / 1000;
            vec![answer(format!("{} d {} h {} min", s / 86_400, s % 86_400 / 3600, s % 3600 / 60), "Since Windows last started")]
        }
        _ => Vec::new(),
    }
}

// ---------------------------------------------------------------- emoji

const EMOJI: &str = "😀 grinning smile happy|😃 smiley happy|😄 smile laugh|😁 beaming grin|😆 laughing|😅 sweat smile relief|🤣 rofl rolling laughing|😂 joy tears laugh cry|🙂 slight smile|🙃 upside down|😉 wink|😊 blush happy|😇 angel innocent|🥰 love hearts face|😍 heart eyes love|🤩 star struck wow|😘 kiss blow|😋 yum tasty|😛 tongue|😜 wink tongue|🤪 zany crazy|🤗 hug|🤭 oops giggle|🤫 shush quiet secret|🤔 thinking hmm|🤐 zipper mouth|😐 neutral|😑 expressionless|😶 no mouth|😏 smirk|😒 unamused|🙄 eye roll|😬 grimace awkward|😌 relieved|😔 pensive sad|😪 sleepy|😴 sleeping zzz|😷 mask sick|🤒 fever ill|🤢 nauseated|🥵 hot heat|🥶 cold freezing|🥴 woozy|🤯 mind blown exploding|🥳 party celebrate|😎 cool sunglasses|🤓 nerd|😕 confused|😟 worried|🙁 frown|😮 open mouth surprised|😲 astonished shocked|😳 flushed embarrassed|🥺 pleading puppy|😨 fearful scared|😰 anxious sweat|😢 cry sad tear|😭 sob crying loud|😱 scream fear|😖 confounded|😩 weary tired|😤 huff frustrated|😡 angry mad pout|🤬 swearing cursing|💀 skull dead|💩 poop|🤡 clown|👻 ghost|👽 alien|🤖 robot|😺 cat smile|🙈 see no evil monkey|🙉 hear no evil|🙊 speak no evil|👋 wave hello bye|🤚 raised back hand|✋ hand stop high five|👌 ok okay perfect|🤏 pinch small|✌️ victory peace|🤞 fingers crossed luck|🤟 love you gesture|🤘 rock horns|🤙 call me shaka|👈 point left|👉 point right|👆 point up|👇 point down|👍 thumbs up yes good like|👎 thumbs down no bad|✊ fist|👊 punch fist bump|👏 clap applause|🙌 raised hands praise|👐 open hands|🤲 palms up|🤝 handshake deal|🙏 pray thanks please|✍️ writing|💪 muscle strong flex|🧠 brain|👀 eyes look|👁️ eye|👶 baby|🧑 person|👨‍💻 developer coder man|👩‍💻 developer coder woman|🧑‍🎓 student graduate|🤷 shrug whatever|🤦 facepalm|🙋 raise hand|💃 dance|🏃 run running|❤️ red heart love|🧡 orange heart|💛 yellow heart|💚 green heart|💙 blue heart|💜 purple heart|🖤 black heart|🤍 white heart|💔 broken heart|💕 two hearts|💖 sparkling heart|💯 hundred perfect|💥 boom collision|💫 dizzy star|💦 sweat drops|💨 dash wind fast|🔥 fire lit hot|✨ sparkles shine new|⭐ star|🌟 glowing star|⚡ lightning zap fast|☀️ sun sunny|🌙 moon night|🌈 rainbow|☁️ cloud|🌧️ rain|❄️ snow cold|🌊 wave ocean|🌱 seedling grow plant|🌳 tree|🌸 blossom flower|🌹 rose|🍀 clover luck|🐶 dog puppy|🐱 cat|🐭 mouse|🦊 fox|🐻 bear|🐼 panda|🐸 frog|🐵 monkey|🐔 chicken|🐧 penguin|🦄 unicorn|🐝 bee|🐛 bug|🦋 butterfly|🐢 turtle slow|🐍 snake python|🐙 octopus|🐳 whale|🍎 apple fruit|🍌 banana|🍕 pizza|🍔 burger|🍟 fries|🌮 taco|🍜 noodles ramen|🍣 sushi|🍰 cake slice|🎂 birthday cake|🍫 chocolate|🍿 popcorn|☕ coffee tea hot|🍵 green tea|🍺 beer|🍷 wine|🥂 cheers toast|⚽ soccer football|🏀 basketball|🏏 cricket|🎾 tennis|🏆 trophy win|🥇 gold medal first|🎯 target goal bullseye|🎮 game controller|🎲 dice|🎨 art palette|🎬 movie clapper|🎤 microphone sing|🎧 headphones music|🎵 music note|🎸 guitar|🚗 car|🚕 taxi|🚌 bus|🚲 bicycle bike|✈️ airplane flight travel|🚀 rocket launch ship|🏠 home house|🏢 office building|🌍 earth globe world|🗺️ map|⏰ alarm clock|⏳ hourglass waiting|📅 calendar date|📌 pin pushpin|📍 location pin|📎 paperclip attach|✂️ scissors cut|🔒 lock secure|🔓 unlock|🔑 key|🔨 hammer build|🛠️ tools fix|⚙️ gear settings|🧪 test tube experiment|💻 laptop computer|🖥️ desktop monitor|⌨️ keyboard|🖱️ mouse computer|📱 phone mobile|💡 idea bulb light|🔋 battery|🔌 plug|📷 camera photo|📦 package box ship|📧 email mail|📨 incoming mail|📝 memo note write|📄 document page|📁 folder|📊 chart bar|📈 chart up growth|📉 chart down|🔍 search magnify|🔗 link chain|💰 money bag|💳 card payment|🎁 gift present|🎉 party popper celebrate tada|🎊 confetti|🔔 bell notification|🔕 mute bell|📣 megaphone announce|💬 speech chat comment|💭 thought|✅ check done yes tick|☑️ checkbox|✔️ check mark|❌ cross no wrong|⚠️ warning caution|🚫 forbidden prohibited|❓ question|❗ exclamation important|➡️ right arrow|⬅️ left arrow|⬆️ up arrow|⬇️ down arrow|🔄 refresh sync|♻️ recycle|🟢 green circle|🟡 yellow circle|🔴 red circle|🔵 blue circle|🇮🇳 india flag|🏁 finish flag|🚩 red flag";

/// Emoji whose names contain every word of `query`.
pub fn emoji(query: &str, limit: usize) -> Vec<(&'static str, &'static str)> {
    let q = query.to_ascii_lowercase();
    let words: Vec<&str> = q.split_whitespace().collect();
    let mut hits: Vec<(u8, &str, &str)> = EMOJI
        .split('|')
        .filter_map(|e| e.split_once(' '))
        .filter_map(|(c, names)| {
            let all = words.iter().all(|w| names.split(' ').any(|n| n.starts_with(w)));
            all.then(|| (u8::from(!words.first().is_none_or(|w| names.starts_with(w))), c, names))
        })
        .collect();
    hits.sort_by_key(|h| h.0);
    hits.into_iter().take(limit).map(|h| (h.1, h.2)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours() {
        assert_eq!(parse_colour("#fa0"), Some(0xFFAA00));
        assert_eq!(parse_colour("rgb(79, 140, 255)"), Some(0x4F8CFF));
        assert_eq!(parse_colour("#hello"), None);
        assert_eq!(colour_formats(0xFF0000)[2].0, "hsl(0, 100%, 50%)");
    }

    #[test]
    fn bases() {
        assert_eq!(base("255 in hex").unwrap().value, "0xFF");
        assert_eq!(base("0xff").unwrap().value, "255");
        assert_eq!(base("1010 binary to decimal").unwrap().value, "10");
        assert!(base("255").is_none());
        assert!(base("open brave").is_none());
    }

    #[test]
    fn dates() {
        assert_eq!(civil_days(1970, 1, 1), 0);
        assert_eq!(civil_days(2000, 3, 1), 11_017);
        assert_eq!(weekday(0), "Thursday");
        let today = (2026, 12, 4);
        assert_eq!(parse_date(&["25", "dec"], today, true), Some((2026, 12, 25)));
        assert_eq!(parse_date(&["1", "january"], today, true), Some((2027, 1, 1)));
        assert_eq!(parse_date(&["christmas"], today, false), Some((2025, 12, 25)));
        assert_eq!(parse_date(&["30", "feb"], today, true), None);
        assert_eq!(parse_date(&["lunch"], today, true), None);
    }

    #[test]
    fn emoji_search() {
        assert_eq!(emoji("rocket", 3)[0].0, "🚀");
        assert!(emoji("zzzzzz", 3).is_empty());
    }
}
