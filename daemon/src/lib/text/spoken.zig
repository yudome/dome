const std = @import("std");

const Allocator = std.mem.Allocator;

const yes_words = [_][]const u8{ "yes", "yeah", "yep", "sure", "ok", "okay", "sí", "si", "claro", "dale", "vale", "confirmo" };
const no_words = [_][]const u8{ "no", "nope", "cancel", "stop", "don", "dont", "cancela", "cancelar", "para", "detente" };
const stop_words = [_][]const u8{ "stop", "cancel", "para", "parar", "detente", "cancela", "alto" };
const risky = [_][3][]const u8{
	.{ "delete", "borra", "elimina" },
	.{ "erase", "borra", "elimina" },
	.{ "wipe", "borra", "limpia" },
	.{ "destroy", "destruye", "destruir" },
	.{ "empty", "vacía", "vacia" },
	.{ "kill", "mata", "cierra" },
	.{ "power", "apaga", "apagar" },
};

fn words(text: []const u8) std.mem.TokenIterator(u8, .any) {
	return std.mem.tokenizeAny(u8, text, " \t\r\n.,;:!?\"'()[]-…");
}

fn oneOf(word: []const u8, list: []const []const u8) bool {
	for (list) |item| if (std.ascii.eqlIgnoreCase(word, item)) return true;
	return false;
}

pub fn riskOf(question: []const u8) ?[3][]const u8 {
	var each = words(question);
	while (each.next()) |word| for (risky) |set| if (std.ascii.eqlIgnoreCase(word, set[0])) return set;
	return null;
}

pub fn answer(text: []const u8, question: []const u8) ?bool {
	var agreed = false;
	var named = false;
	const risk = riskOf(question);
	var each = words(text);
	while (each.next()) |word| {
		if (oneOf(word, &no_words)) return false;
		if (oneOf(word, &yes_words)) agreed = true;
		if (risk) |set| if (oneOf(word, &set)) {
			named = true;
		};
	}
	if (!agreed) return null;
	return if (risk == null or named) true else null;
}

pub fn within(few: []const u8, many: []const u8) bool {
	var each = words(few);
	var count: usize = 0;
	while (each.next()) |word| : (count += 1) {
		var rest = words(many);
		while (rest.next()) |other| {
			if (std.ascii.eqlIgnoreCase(word, other)) break;
		} else return false;
	}
	return count > 0;
}

pub fn typed(text: []const u8) ?bool {
	var each = words(text);
	var count: usize = 0;
	while (each.next()) |_| count += 1;
	return if (count <= 3) answer(text, "") else null;
}

pub fn isStop(text: []const u8) bool {
	var each = words(text);
	var count: usize = 0;
	var hit = false;
	while (each.next()) |word| : (count += 1) hit = hit or oneOf(word, &stop_words);
	return hit and count <= 4;
}

pub fn literal(arena: Allocator, text: []const u8, punctuation: bool) ![]const u8 {
	var out: std.ArrayList(u8) = .empty;
	var view = std.unicode.Utf8View.initUnchecked(text).iterator();
	while (view.nextCodepointSlice()) |slice| {
		if (slice.len == 1 and std.ascii.isControl(slice[0])) {
			if (out.items.len > 0 and out.items[out.items.len - 1] != ' ') try out.append(arena, ' ');
			continue;
		}
		if (!punctuation) {
			if (std.mem.indexOfScalar(u8, ".,;:!?", slice[0]) != null or oneOf(slice, &.{ "¿", "¡", "…" })) continue;
			if (slice.len == 1) {
				try out.append(arena, std.ascii.toLower(slice[0]));
				continue;
			}
		}
		try out.appendSlice(arena, slice);
	}
	return std.mem.trim(u8, out.items, " ");
}

test "spoken answers in two languages, and a risky one must name the act" {
	const q = "Move 3 files to Documents?";
	try std.testing.expectEqual(true, answer("Yes.", q).?);
	try std.testing.expectEqual(true, answer("Sí, claro", q).?);
	try std.testing.expectEqual(false, answer("yes no", q).?);
	try std.testing.expectEqual(false, answer("No, cancela", q).?);
	try std.testing.expect(answer("um what", q) == null);
	try std.testing.expect(answer("yes", "Delete 3 files?") == null);
	try std.testing.expectEqual(true, answer("Yes, delete!", "Delete 3 files?").?);
	try std.testing.expectEqual(true, answer("sí, borra", "Delete 3 files?").?);
	try std.testing.expectEqual(true, typed("yes").?);
	try std.testing.expectEqual(false, typed("No thanks").?);
	try std.testing.expect(typed("yes but send it to Ana instead") == null and typed("what?") == null);
	try std.testing.expect(isStop("Stop!") and isStop("para, para") and !isStop("stopwatch"));
	try std.testing.expect(!isStop("then go to the next stop on the list"));
}

test "words are found whole and in any order" {
	try std.testing.expect(within("final", "Final, today") and within("today final", "Final, today"));
	try std.testing.expect(!within("fin", "Final, today") and !within("", "Final") and !within("final draft", "Final, today"));
}

test "dictated text never holds a line break" {
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	try std.testing.expectEqualStrings("Rm -rf. ¿Qué?", try literal(arena.allocator(), "Rm -rf.\r\n¿Qué?\n", true));
	try std.testing.expectEqualStrings("hola qué tal", try literal(arena.allocator(), "¡Hola, qué tal!", false));
}
