//! Programs and libraries: Mach-O, ELF and PE. What kind they are, for which processors, and whether they are signed.

use super::Group;
use super::photo::{be, le};

pub fn read(b: &[u8]) -> Option<Group> {
    let mut g = Group::new("Program");
    match b {
        [0x7f, b'E', b'L', b'F', ..] => elf(b, &mut g),
        [b'M', b'Z', ..] => pe(b, &mut g)?,
        [0xca, 0xfe, 0xba, 0xbe | 0xbf, ..] => {
            let wide = b[3] == 0xbf;
            // Java's classes start with the same number, and then a version that is larger than any count.
            let count = be(b, 4, 4).filter(|n| (1..=20).contains(n))? as usize;
            let size = if wide { 32 } else { 20 };
            let one = |i: usize| {
                let at = 8 + i * size;
                let from = if wide { be(b, at + 8, 8)? } else { be(b, at + 8, 4)? };
                Some((processor(be(b, at, 4)? as u32, be(b, at + 4, 4)? as u32), usize::try_from(from).ok()?))
            };
            let parts: Vec<(String, usize)> = (0..count).filter_map(one).collect();
            mach(b.get(parts.first()?.1..)?, &mut g)?;
            g.rows.retain(|r| r.0 != "Processors");
            g.rows.insert(1.min(g.rows.len()), ("Processors".into(), parts.iter().map(|p| &*p.0).collect::<Vec<_>>().join(", ")));
        }
        _ => mach(b, &mut g)?,
    }
    Some(g)
}

/// Apple's processors by their numbers.
fn processor(kind: u32, more: u32) -> String {
    match (kind, more & 0xff) {
        (0x0100_000c, 2) => "Apple silicon (arm64e)",
        (0x0100_000c, _) => "Apple silicon (arm64)",
        (0x0200_000c, _) => "arm64, 32 bits",
        (0x0100_0007, 8) => "Intel (x86_64h)",
        (0x0100_0007, _) => "Intel (x86_64)",
        (7, _) => "Intel, 32 bits",
        (12, _) => "ARM, 32 bits",
        (18 | 0x0100_0012, _) => "PowerPC",
        _ => return format!("Number {kind}"),
    }
    .into()
}

fn mach(b: &[u8], g: &mut Group) -> Option<()> {
    let (wide, small) = match b.get(..4)? {
        [0xcf, 0xfa, 0xed, 0xfe] => (true, true),
        [0xce, 0xfa, 0xed, 0xfe] => (false, true),
        [0xfe, 0xed, 0xfa, 0xcf] => (true, false),
        [0xfe, 0xed, 0xfa, 0xce] => (false, false),
        _ => return None,
    };
    let n = |at: usize| if small { le(b, at, 4) } else { be(b, at, 4) }.map(|n| n as u32);
    g.say(
        "Kind",
        match n(12)? {
            1 => "Object file",
            2 => "Program for macOS or another system of Apple",
            4 => "Memory of a crashed program",
            6 => "Library",
            7 => "Loader of libraries",
            8 => "Bundle",
            10 => "Debugging symbols",
            11 => "Kernel extension",
            _ => "Mach-O file",
        },
    );
    g.say("Processors", processor(n(4)?, n(8)?));
    let mut at = if wide { 32 } else { 28 };
    let mut signed = "No";
    let mut team = String::new();
    let version = |v: u32| if v & 255 == 0 { format!("{}.{}", v >> 16, v >> 8 & 255) } else { format!("{}.{}.{}", v >> 16, v >> 8 & 255, v & 255) };
    for _ in 0..n(16)?.min(10_000) {
        let (Some(command), Some(size)) = (n(at), n(at + 4).filter(|s| *s >= 8)) else { break };
        match command {
            0x32 => {
                let system = match n(at + 8) {
                    Some(1) => "macOS",
                    Some(2 | 7) => "iOS",
                    Some(3 | 8) => "tvOS",
                    Some(4 | 9) => "watchOS",
                    Some(11 | 12) => "visionOS",
                    Some(6) => "Mac Catalyst",
                    _ => "version",
                };
                g.say("Needs", format!("{system} {} or newer", version(n(at + 12).unwrap_or(0))));
                g.say("Built for", format!("{system} {}", version(n(at + 16).unwrap_or(0))));
            }
            0x24 => g.say("Needs", format!("macOS {} or newer", version(n(at + 8).unwrap_or(0)))),
            0x1d => {
                let (from, len) = (n(at + 8).unwrap_or(0) as usize, n(at + 12).unwrap_or(0) as usize);
                let part = from.checked_add(len).and_then(|end| b.get(from..end)).unwrap_or_default();
                (signed, team) = signature(part);
            }
            _ => {}
        }
        at = at.checked_add(size as usize)?;
    }
    g.say("Signed", signed);
    g.say("Team", team);
    Some(())
}

/// Who signed, as far as the file says it. Nothing is checked.
fn signature(b: &[u8]) -> (&'static str, String) {
    let (mut by, mut team) = ("On the computer that made it, without a certificate", String::new());
    for i in 0..be(b, 8, 4).unwrap_or(0).min(100) as usize {
        let Some(at) = be(b, 16 + i * 8, 4).map(|a| a as usize) else { break };
        let len = be(b, at + 4, 4).unwrap_or(0) as usize;
        match be(b, at, 4) {
            Some(0xfade_0b01) if len > 8 => by = "With a certificate, which was not checked",
            Some(0xfade_0c02) if be(b, at + 8, 4).is_some_and(|v| v >= 0x20200) && team.is_empty() => {
                let from = at.saturating_add(be(b, at + 48, 4).unwrap_or(0) as usize);
                let name = b.get(from..).unwrap_or_default().split(|c| *c == 0).next().unwrap_or_default();
                if from > at && name.len() < 40 && name.iter().all(u8::is_ascii_alphanumeric) {
                    team = String::from_utf8_lossy(name).into_owned();
                }
            }
            _ => {}
        }
    }
    (by, team)
}

fn elf(b: &[u8], g: &mut Group) {
    let (wide, small) = (b.get(4) == Some(&2), b.get(5) != Some(&2));
    let n = |at: usize, count: usize| if small { le(b, at, count) } else { be(b, at, count) }.unwrap_or(0);
    let (table, size, count) = if wide { (n(32, 8), n(54, 2), n(56, 2)) } else { (n(28, 4), n(42, 2), n(44, 2)) };
    // A loader is named in what can be started.
    let (mut loader, mut linked) = (String::new(), false);
    for i in 0..count.min(1000) {
        let Some(at) = table.checked_add(i * size).and_then(|a| usize::try_from(a).ok()).filter(|a| *a < b.len()) else { break };
        let (from, len) = if wide { (n(at + 8, 8), n(at + 32, 8)) } else { (n(at + 4, 4), n(at + 16, 4)) };
        match n(at, 4) {
            3 if len < 1000 => {
                let from = usize::try_from(from).unwrap_or(usize::MAX);
                let name = from.checked_add(len as usize).and_then(|end| b.get(from..end)).unwrap_or_default();
                loader = String::from_utf8_lossy(name).trim_end_matches('\0').to_owned();
            }
            2 => linked = true,
            _ => {}
        }
    }
    let system = match b.get(7) {
        Some(9) => "FreeBSD",
        Some(2) => "NetBSD",
        Some(12) => "OpenBSD",
        _ => "Linux or a similar system",
    };
    g.say(
        "Kind",
        match n(16, 2) {
            1 => "Object file".into(),
            3 if loader.is_empty() => format!("Library for {system}"),
            2 | 3 => format!("Program for {system}"),
            4 => "Memory of a crashed program".into(),
            _ => "ELF file".into(),
        },
    );
    let bits = if wide { "64" } else { "32" };
    let name = match n(18, 2) {
        3 => "Intel, 32 bits".into(),
        62 => "Intel and AMD (x86_64)".into(),
        40 => "ARM, 32 bits".into(),
        183 => "ARM (arm64)".into(),
        243 => format!("RISC-V, {bits} bits"),
        20 | 21 => format!("PowerPC, {bits} bits"),
        8 => format!("MIPS, {bits} bits"),
        22 => "IBM Z".into(),
        258 => "LoongArch".into(),
        x => format!("Number {x}"),
    };
    g.say("Processors", name);
    g.say("Libraries", if linked { "Loads others when it starts" } else { "Needs no others" });
    g.say("Loader", loader);
}

fn pe(b: &[u8], g: &mut Group) -> Option<()> {
    let at = le(b, 60, 4)? as usize;
    if b.get(at..at.checked_add(4)?) != Some(b"PE\0\0") {
        g.say("Kind", "Program for MS-DOS");
        return Some(());
    }
    let n = |from: usize, count: usize| le(b, at + from, count).unwrap_or(0);
    let wide = n(24, 2) == 0x20b;
    let system = match n(92, 2) {
        1 => "Driver for Windows",
        3 => "Program for the command line of Windows",
        10..=13 => "Program for EFI, which starts a computer",
        _ => "Program for Windows",
    };
    g.say("Kind", if n(22, 2) & 0x2000 != 0 { "Library for Windows" } else { system });
    let name = match n(4, 2) {
        0x14c => "Intel, 32 bits".into(),
        0x8664 => "Intel and AMD (x86_64)".into(),
        0xaa64 => "ARM (arm64)".into(),
        0x1c0 | 0x1c4 => "ARM, 32 bits".into(),
        x => format!("Number {x}"),
    };
    g.say("Processors", name);
    g.say("Needs", format!("Windows {}.{} or newer", n(72, 2), n(74, 2)));
    // The fifth of the places in the header is that of the signature, and the fifteenth that of .NET.
    let places = if wide { 24 + 112 } else { 24 + 96 };
    g.say("Signed", if n(places + 4 * 8 + 4, 4) > 0 { "With a certificate, which was not checked" } else { "No" });
    if n(places + 14 * 8 + 4, 4) > 0 {
        g.say("Runs on", ".NET");
    }
    Some(())
}
