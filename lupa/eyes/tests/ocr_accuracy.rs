mod common;

use ab_glyph::FontVec;
use lupa_eyes::{Ep, Ocr, Pipeline, Rect};
use std::time::Instant;

fn strings() -> Vec<String> {
    let bases = [
        "File", "Edit", "View", "Go", "Help", "Save", "Save As", "Open File", "New Folder",
        "Close Window", "Cancel", "Apply", "Delete", "Copy", "Cut", "Paste", "Undo", "Redo",
        "Find", "Replace", "Settings", "Preferences", "Downloads", "Documents", "Pictures",
        "Music", "Videos", "Desktop", "Terminal", "Network", "Wireless", "Bluetooth", "Volume",
        "Brightness", "Notifications", "Appearance", "Display", "Keyboard", "Mouse", "Touchpad",
        "Printers", "Sound", "Power", "Battery", "Storage", "Memory", "Processes", "Search",
        "Recent Files", "Home", "Trash", "Are you sure?", "No results found", "Save changes?",
        "Connecting to network...", "Updated 2 minutes ago", "3 items selected",
        "Upload failed (Error 42)", "Downloading update 12%", "Last modified 2026-12-16",
        "Welcome back, user", "Type a command", "Show hidden files", "System Information",
        "Disk Usage 64%", "CPU: 23%  RAM: 4.1 GB", "Time remaining: 3h 20m", "Wired connection",
        "VPN connected", "Airplane mode", "Do not disturb", "Night light", "Color profile",
        "Default browser", "File manager", "Text editor", "Image viewer", "Media player",
        "Archive manager", "Document viewer", "Password manager", "Software updates",
        "Applications", "System Monitor", "Disk Utility", "Backup and Restore",
        "User Accounts", "Region and Language", "Date and Time", "Accessibility",
        "Privacy", "Sharing", "Windows", "Workspaces", "Multitasking", "Panel", "Dock",
        "Top Bar", "Fonts", "Icons", "Cursor", "Window Titles", "Button Layout",
        "New Tab", "Reload", "Bookmark", "History", "Bookmarks", "Zoom In", "Zoom Out",
        "Reset Zoom", "Full Screen", "Print Preview", "Page Setup", "Export as PDF",
        "Share", "Rename", "Move To", "Copy To", "Open With...", "Properties",
        "Select All", "Deselect All", "Invert Selection", "Sort by Name", "Sort by Date",
        "Sort by Size", "Sort by Type", "Show Icons", "Show List", "Refresh",
        "Mount", "Unmount", "Eject", "Format", "Check", "Repair", "Encrypt", "Decrypt",
        "Play", "Pause", "Stop", "Next Track", "Previous Track", "Shuffle", "Repeat",
        "Mute", "Unmute", "Volume Up", "Volume Down", "Captions", "Fullscreen",
        "Take Screenshot", "Record Video", "Camera", "Microphone", "Speakers", "Headphones",
        "Lock Screen", "Log Out", "Shut Down", "Restart", "Suspend", "Switch User",
        "Sign In", "Sign Out", "Create Account", "Forgot Password?", "Email Address",
        "Username", "Password", "Remember Me", "Two-factor authentication",
        "Inbox (12)", "Compose", "Reply", "Reply All", "Forward", "Send", "Drafts",
        "Sent Items", "Junk Mail", "Archive", "Spam", "Attachments (3)", "Mark as Read",
        "Mark as Unread", "Move to Trash", "Empty Trash", "Restore", "Empty Folder",
        "New Message", "Search Mail", "All Mail", "Starred", "Important", "Categories",
        "Meeting at 2:30 PM", "Lunch with team", "Project deadline Friday",
        "Invoice #1042 due", "Re: Design review", "Fwd: Release notes",
        "Your package has shipped", "Verify your email address", "Welcome to the team!",
        "Weekly Report — Week 50", "Quick Settings", "Connected Devices", "Nearby Devices",
        "Wi-Fi", "Ethernet", "Mobile Broadband", "Proxy", "DNS", "IPv4 Address",
        "Hardware Address", "Default Route", "Link Speed: 1 Gbps", "Signal Strength: Good",
        "Download Speed: 42 Mbps", "Upload Speed: 8 Mbps", "Ping: 24 ms",
        "Authentication Required", "Enter the network password", "Caps Lock is on",
        "Incorrect password. Try again.", "Account locked", "Session expired",
        "Update available", "Restart required", "Install Now", "Remind Me Later",
        "Release Notes", "Version 3.7.0", "Check for Updates", "Automatic Updates",
        "Backup completed successfully", "Backup in progress...", "Restore from backup",
        "Free space: 64.2 GB", "Total size: 128 GB", "Used space: 51%",
        "Name", "Size", "Type", "Modified", "Permissions", "Owner", "Group",
        "Read, Write", "Read Only", "Executable", "Folder", "Document", "Spreadsheet",
        "Presentation", "Image", "Audio File", "Video File", "Archives", "Installer",
        "Configuration File", "Source Code", "Plain Text", "Markdown", "JSON", "HTML",
        "Select an application", "Open", "Open Containing Folder", "Run in Terminal",
        "View Documentation", "Report a Problem", "About This System", "Licenses",
        "Credits", "Terms of Service", "Privacy Policy", "Help & Support", "Keyboard Shortcuts",
        "Search manually", "Clear recent history", "Always ask", "Never ask again",
        "Allow", "Block", "Deny", "Accept", "Decline", "Continue", "Back", "Next", "Finish",
        "Skip", "Retry", "Ignore", "Dismiss", "Learn More", "Show Details", "Hide Details",
        "Expand All", "Collapse All", "Add to Favorites", "Remove from Favorites",
        "Pin to Top", "Unpin", "Duplicate", "Lock", "Unlock", "Protect", "Trust",
        "Verify", "Scan Now", "Quarantine", "Allow Once", "Allow Always", "Blocked",
        "Firewall", "Antivirus", "Security", "Updates", "Legacy Support", "Advanced",
        "Developer Options", "Experimental Features", "Send Feedback", "Join Beta",
        "Run Benchmark", "System Logs", "Crash Reports", "Telemetry", "Usage Data",
        "Clear Cache", "Default Settings", "Reset All Settings", "Import", "Export",
    ];
    let mut out: Vec<String> = bases.iter().map(|s| (*s).to_string()).collect();
    let suffixes = [
        " (Ctrl+S)", " - /home/user", " 100%", " [12]", " *", " — Draft", " | Online",
        " (3)", " 2026-12-16", " 14:35", " (Admin)", " — Modified", " .txt", " .png",
        " 1.2 MB", " 2 items", " (Read-only)",
    ];
    let mut i = 0;
    while out.len() < 300 {
        let b = bases[i % bases.len()];
        let s = suffixes[i % suffixes.len()];
        out.push(format!("{b}{s}"));
        i += 1;
    }
    out.truncate(300);
    out
}

fn edit_distance(a: &[char], b: &[char]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        cur[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            cur[j + 1] = (prev[j + 1] + 1)
                .min(cur[j] + 1)
                .min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

fn ocr_from_env(ep: Ep) -> Ocr {
    let name = Ocr::model_from_env();
    Ocr::for_model(&name, ep).unwrap()
}

#[test]
fn ocr_cer_on_rendered_ui_text() {
    let ep = Ep::from_env();
    let fonts: Vec<FontVec> = common::load_fonts();
    let texts = strings();
    let mut ocr = ocr_from_env(ep);
    ocr.warmup().unwrap();
    let mut total_err = 0usize;
    let mut total_len = 0usize;
    let mut latencies = Vec::new();
    let mut misses = 0usize;
    for (i, gt) in texts.iter().enumerate() {
        let font = &fonts[i % fonts.len()];
        let px = 11.0 + (i % 6) as f32;
        let light = i % 2 == 0;
        let img = common::render_line(font, gt, px, light);
        let full = Rect::new(0, 0, img.width as i32, img.height as i32);
        let t0 = Instant::now();
        let boxes = ocr.recognize(&img, full).unwrap();
        latencies.push(t0.elapsed().as_secs_f64() * 1000.0);
        let mut sorted = boxes;
        sorted.sort_by_key(|b| (b.rect.y / 8, b.rect.x));
        let pred = sorted
            .iter()
            .map(|b| b.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let pred = pred.trim().to_string();
        let a: Vec<char> = gt.chars().collect();
        let b: Vec<char> = pred.chars().collect();
        let d = edit_distance(&a, &b);
        if d > 0 && misses < 12 {
            println!("MISS size={px} light={light} gt={gt:?} pred={pred:?} dist={d}");
            misses += 1;
        }
        total_err += d;
        total_len += a.len();
    }
    let cer = total_err as f64 / total_len as f64;
    latencies.sort_by(|x, y| x.total_cmp(y));
    let p50 = latencies[latencies.len() / 2];
    let p99 = latencies[latencies.len() * 99 / 100];
    let name = Ocr::model_from_env();
    println!(
        "ocr={name} ep={} cer={:.4} ({}/{}) p50={p50:.2}ms p99={p99:.2}ms",
        ocr.ep(),
        cer,
        total_err,
        total_len
    );
    assert!(cer <= 0.03, "ocr cer {cer}");
}

#[test]
fn ocr_multiline_batch() {
    let ep = Ep::from_env();
    let fonts = common::load_fonts();
    let lines = [
        "Save changes before closing?",
        "Downloads (3 items)",
        "Network: office-5G",
        "Volume 87%",
        "Last modified 2026-12-16",
    ];
    let mut img = lupa_eyes::Rgba::filled(520, 150, [246, 245, 244, 255]);
    let mut gt = String::new();
    for (i, line) in lines.iter().enumerate() {
        let y = 10.0 + i as f32 * 26.0;
        common::draw_text(&mut img, 12.0, y + 14.0, line, &fonts[0], 14.0, [25, 25, 28, 255]);
        if i > 0 {
            gt.push(' ');
        }
        gt.push_str(line);
    }
    let mut pipe = Pipeline::ocr_only(ocr_from_env(ep));
    pipe.set_window(1);
    let boxes = pipe.rescan(std::sync::Arc::new(img)).unwrap();
    let mut found = Vec::new();
    pipe.index().find_text(1, "Downloads", &mut found);
    assert!(!found.is_empty());
    let mut sorted = boxes;
    sorted.sort_by_key(|b| (b.rect.y, b.rect.x));
    let pred = sorted
        .iter()
        .map(|b| b.text.as_deref().unwrap_or(""))
        .collect::<Vec<_>>()
        .join(" ");
    let a: Vec<char> = gt.chars().collect();
    let b: Vec<char> = pred.chars().collect();
    let d = edit_distance(&a, &b);
    let cer = d as f64 / a.len() as f64;
    println!("multiline boxes={} cer={cer:.4} pred={pred:?}", sorted.len());
    assert!(cer <= 0.03, "multiline cer {cer}");
}
