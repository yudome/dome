#!/usr/bin/env python3
import json
import os
import random
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "train"))
import paths

FONTS = [
    "/usr/share/fonts/TTF/DejaVuSans.ttf",
    "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/TTF/DejaVuSansMono.ttf",
    "/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
    "/usr/share/fonts/liberation/LiberationSerif-Regular.ttf",
]

TEXTS = [
    "Save",
    "Cancel",
    "Open File",
    "Edit",
    "View",
    "Help",
    "Settings",
    "Search",
    "Click Send",
    "Type here",
    "Confirm",
    "Delete",
    "Undo",
    "Redo",
    "Close window",
    "Download",
    "Upload",
    "Profile",
    "Calendar",
    "Inbox",
    "Terminal",
    "Browser",
    "Volume",
    "Play",
    "Pause",
    "Next",
    "Previous",
    "Save changes before closing?",
    "Discard",
    "Apply",
    "Reset",
    "New document",
    "Recent files",
    "Project folder",
    "Line 12, column 4",
    "src/main.rs",
    "localhost:8080",
    "user@example.com",
    "2026-12-16",
    "12:45",
    "File manager",
    "Show hidden files",
    "Copy to clipboard",
    "Paste",
    "Select all",
    "Find and replace",
    "Compress archive",
    "Extract here",
    "Properties",
    "Rename",
    "Move to trash",
    "Open in new tab",
    "Reload page",
    "Bookmarks",
    "History",
    "Downloads",
    "Zoom in",
    "Zoom out",
    "Full screen",
    "Notifications",
    "Connected",
    "Offline",
    "Battery 87%",
    "Wi-Fi",
    "Bluetooth",
    "Night mode",
    "Lock screen",
    "Sign out",
    "Sign in",
    "Create account",
    "Password",
    "Username",
    "Remember me",
    "Forgot password",
    "Send message",
    "Drafts",
    "Trash",
    "Archive",
    "Reply",
    "Forward",
    "Attach file",
    "Subject",
    "Recipients",
    "Meeting notes",
    "Add event",
    "This week",
    "Tomorrow",
    "Yesterday",
    "Total 42.50",
    "Tax included",
    "Checkout",
    "Continue",
    "Back",
    "Finish",
    "Install update",
    "Restart now",
    "Later",
    "Allow",
    "Deny",
    "Error: connection refused",
    "Saved successfully",
    "Loading...",
]


def main():
    out_dir = sys.argv[1] if len(sys.argv) > 1 else str(paths.eval() / "ocr")
    os.makedirs(out_dir, exist_ok=True)
    fonts = [path for path in FONTS if os.path.exists(path)]
    if not fonts:
        raise SystemExit("no usable fonts found")
    rng = random.Random(42)
    manifest_path = os.path.join(out_dir, "manifest.jsonl")
    rows = []
    total = 200
    for index in range(total):
        font_path = fonts[index % len(fonts)] if index < len(fonts) else rng.choice(fonts)
        size = rng.choice([12, 13, 14, 16, 18, 20, 22, 24])
        text = TEXTS[index % len(TEXTS)] if index < len(TEXTS) else rng.choice(TEXTS)
        font = ImageFont.truetype(font_path, size)
        dark = rng.random() < 0.35
        background = (rng.randint(225, 255), rng.randint(225, 255), rng.randint(225, 255)) if dark else (rng.randint(15, 55), rng.randint(15, 55), rng.randint(15, 55))
        if dark:
            foreground = (rng.randint(0, 60), rng.randint(0, 60), rng.randint(0, 60))
        else:
            foreground = (rng.randint(200, 255), rng.randint(200, 255), rng.randint(200, 255))
        probe = Image.new("RGB", (16, 16))
        draw_probe = ImageDraw.Draw(probe)
        box = draw_probe.textbbox((0, 0), text, font=font)
        width = max(40, box[2] - box[0] + 24)
        height = max(28, box[3] - box[1] + 16)
        image = Image.new("RGB", (width, height), background)
        draw = ImageDraw.Draw(image)
        draw.text((12 - box[0], 8 - box[1]), text, font=font, fill=foreground)
        name = f"{index:04d}.png"
        image.save(os.path.join(out_dir, name))
        rows.append(
            {
                "image": name,
                "text": text,
                "font": os.path.basename(font_path),
                "size": size,
            }
        )
    with open(manifest_path, "w", encoding="utf-8") as handle:
        for row in rows:
            handle.write(json.dumps(row) + "\n")


if __name__ == "__main__":
    main()
