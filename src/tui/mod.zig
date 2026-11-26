const screen = @import("screen.zig");
const progress = @import("progress.zig");

pub const available = screen.available;
pub const screenAvailable = screen.screenAvailable;
pub const Session = screen.Session;
pub const Item = screen.Item;
pub const Answer = screen.Answer;
pub const Tab = screen.Tab;
pub const Action = screen.Action;
pub const Browser = screen.Browser;
pub const pick = screen.pick;

pub const Progress = progress.Progress;
pub const Dl = progress.Dl;
pub const tail = progress.tail;

pub const primitives = struct {
    pub const bar = @import("primitives/bar.zig");
    pub const spinner = @import("primitives/spinner.zig");
};
