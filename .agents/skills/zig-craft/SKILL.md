---
name: zig-craft
description: "Zig 0.17 from correct to top-tier: current APIs and migrations (std.Io, process.Init, unmanaged collections, build.zig), plus comptime over runtime, real std.Io concurrency, zero-alloc formatting, honest error handling, data-oriented layout, SIMD and build tuning. Use whenever writing, reviewing, porting, optimizing or auditing Zig code, in daemon/ or anywhere."
license: MIT
compatibility: Requires a Zig 0.17.x compiler; development snapshots may change.
---

# Zig craft

Write Zig that uses the language, not C with `const`. Section 0 makes code compile on 0.17; the rest makes it good. The installed compiler and std are the authority: when this file and `zig env` `.std_dir` disagree, the std wins.

Start of any Zig task: `scripts/check-zig-version.sh` (must be 0.17.x), then `scripts/audit.sh [dir]` (default `daemon/src`). The audit counts every smell below; a change should never raise a count.

## 0. The 0.17 API (don't write older Zig)

Verify locally first: `zig env` for `.version`, `.std_dir`, `.lib_dir`; grep `.std_dir` for exact signatures; `zig std` for docs; compile the smallest example before touching production code. Never hardcode another machine's Zig path. Old blog/LLM examples are usually 0.11–0.14 and wrong.

Model: pass `std.Io` to anything doing I/O, sleep, time or secure randomness. Readers/writers are concrete types exposing `std.Io.Reader` / `std.Io.Writer`. Collections don't store an allocator. `std.lang` replaces deprecated `std.builtin`.

Entrypoint (`main()`, `main(init: std.process.Init.Minimal)` and `main(init: std.process.Init)` all work):

```zig
pub fn main(init: std.process.Init) !void {
    const args = try init.minimal.args.toSlice(init.arena.allocator());
    _ = args;
    var buffer: [4096]u8 = undefined;
    var file_writer: std.Io.File.Writer = .init(.stdout(), init.io, &buffer);
    const w = &file_writer.interface;
    try w.print("hello {s}\n", .{"0.17"});
    try w.flush();
}
```

`std.debug.print` is for diagnostics only. Always `flush` buffered writers. Env and args come from `std.process.Init`, not process globals.

I/O:

```zig
var input: std.Io.Reader = .fixed("abc");
_ = try input.takeByte();
var storage: [128]u8 = undefined;
var output: std.Io.Writer = .fixed(&storage);
try output.print("{d}", .{42});
_ = output.buffered();

const data = try std.Io.Dir.cwd().readFileAlloc(io, "input.txt", gpa, .limited(1024 * 1024));
defer gpa.free(data);
```

The limit is an exclusive ceiling; hitting it returns `error.StreamTooLong`.

| Old | 0.17 |
|---|---|
| `std.io` | `std.Io` |
| `std.io.fixedBufferStream` | `std.Io.Reader.fixed` / `std.Io.Writer.fixed` |
| `readByte` / `readInt` / `readBytesNoEof(N)` | `takeByte` / `takeInt` / `takeArray(N)` |
| `std.time.sleep` | `io.sleep(.fromMilliseconds(n), .awake)` (`Io.Duration`, `Io.Clock`) |
| `std.crypto.random` | randomness through `std.Io` |
| `std.net` | `std.Io.net` |
| `ArrayList(T).init(gpa)` | `ArrayList(T) = .empty` or `try .initCapacity(gpa, n)`; pass `gpa` to `append`, `appendSlice`, `deinit`, `toOwnedSlice` |
| `popOrNull()` | `pop()` returns `?T` |
| old hash map names | `std.array_hash_map.Auto` / `.String` / `.Custom` |
| `mem.indexOf*` / `lastIndexOf*` | `mem.find*` (`find`, `findScalar`, `findScalarLast`, `findAny`) |
| `containsAtLeast(…, count, elem)` | `containsAtLeastScalar(T, slice, element, minimum)` |
| `mem.copyForwards` / `copyBackwards` | `@memmove` |
| `std.fmt.format(w, …)` | `w.print(…)` |
| `@Type(.int / .pointer / .@"struct" / .@"enum" / .@"union" / .@"fn")` | `@Int`, `@Pointer`, `@Struct`, `@Enum`, `@Union`, `@Fn`; `@Tuple(types)`; `@EnumLiteral()` |
| `@cImport` | `b.addTranslateC(...)` module imported as `@import("c")`, or hand-written `extern fn` |
| `std.BoundedArray` | `[N]T` + len |

Formatting: `{f}` calls a value's `format`, `{any}` is structural, `{x}`/`{X}` hex bytes, `{B}`/`{Bi}` sizes, `{D}` durations. Formatter signature:

```zig
pub fn format(self: @This(), w: *std.Io.Writer) std.Io.Writer.Error!void {
    try w.print("{d}", .{self.number});
}
```

Vector/array value coercion doesn't make pointers layout-compatible: never `@ptrCast` between `*[N]T` and `*@Vector(N, T)`; convert the value or `@bitCast`.

Build (`build.zig`): create the root module explicitly and put C sources, imports, include paths, libraries, `link_libc` on `exe.root_module`, not on deprecated `Step.Compile` forwarders.

```zig
const exe = b.addExecutable(.{
    .name = "app",
    .root_module = b.createModule(.{
        .root_source_file = b.path("src/main.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{.{ .name = "c", .module = b.addTranslateC(.{
            .root_source_file = b.path("src/api.h"),
            .target = target,
            .optimize = optimize,
        }).createModule() }},
    }),
});
```

`build.zig.zon` needs an enum-literal name and a fingerprint: `.{ .name = .app, .fingerprint = 0x…, .version = "0.1.0", .dependencies = .{} }`. CLI: `zig init --minimal`/`-m`; `zig build test --test-timeout 500ms` (durations need a unit); `zig build --webui`; `Step.Run` generated file args may be cwd-relative.

Porting order: version check → `zig fmt` (parser cascades first) → `build.zig.zon`/`build.zig` → removed builtins and `std.builtin` → `std.process.Init` then thread `std.Io` → readers/writers/files/net → unmanaged collections → formatting and `mem.find*` → narrowest test after each step, then `zig build test`. No compatibility wrappers for older Zig: target the pinned compiler directly.

## 1. Concurrency through std.Io, for real

- `Io.Threaded` with `async_limit = .nothing` runs every `io.async` inline on the caller (std `Io/Threaded.zig`: `busy_count >= async_limit` then `start(...)` directly). `concurrent_limit = .nothing` makes `io.concurrent` return `error.ConcurrencyUnavailable`. That config is single-threaded: `io.async`/`Io.Group` there buys nothing.
- Omit `async_limit` to get `cpu_count - 1` workers. Set a limit only with a measured reason.
- `io.async` = may run in parallel, correct if inline. `io.concurrent` = must run in parallel (a loop that blocks forever, a producer the caller waits on). Pick by semantics, handle `ConcurrencyUnavailable`.
- Prefer `Io.Group` / futures over bare `std.Thread.spawn`. A raw thread escapes cancellation and the Io's limits; justify each one (C library owning its own loop, realtime audio).
- Sync with `Io.Mutex`, `Io.Condition`, `Io.Event`, `Io.Queue(T)`, `Io.RwLock`, `Io.Semaphore`, not spin flags or hand-rolled `std.atomic` waits.
- Always `defer future.cancel(io)` or `group.cancel(io)` right after starting work, so error paths never leak tasks. `cancel` is `await` plus a cancel request; it's idempotent.
- Cancellation is delivered once, at the task's next cancellation point (any `Io` call returning `error.Canceled`). Ignoring `error.Canceled` is almost always a bug: propagate it. To finish a critical section first, use `io.swapCancelProtection(.blocked)` and restore, or `io.recancel()`; long CPU loops call `try io.checkCancel()`.
- Pick the primitive: one result → `io.async` + `Future`; many results of one kind, awaited together → `Io.Group` (each task's resources are freed when that task returns, so a long-lived group fed with `Group.concurrent` doesn't leak; `Group.async` tasks may never run until `await`/`cancel`); first-of-N wins → `Io.Select(Union)`; many low-level ops (reads, writes, timeouts) → `Io.Batch` / `io.operate`.
- Backends: `Io.Threaded` (thread pool, the default), `Io.Evented` (io_uring on Linux, fibers). Code written against `std.Io` runs on both; never assume a task owns an OS thread.
- `io.random(buf)` for fast randomness, `io.randomSecure(buf)` for keys and tokens.

## 2. Comptime does the work once

- String dispatch: never chains of `if (std.mem.eql(u8, cmd, "x"))`. Use `std.meta.stringToEnum(Cmd, s)` + `switch`, or `std.StaticStringMap(V).initComptime(.{...})`. Exhaustive `switch` on an enum means the compiler finds the missing case.
- Tables known at build time (lookup, lowercase maps, protocol names) are `comptime` blocks or `const` arrays, not runtime init.
- Generic containers: `fn Thing(comptime T: type) type`. Validate inputs with `comptime { if (...) @compileError(...) }`.
- `inline for` over `std.meta.fields(T)` for serializers/parsers instead of hand-written per-field code; it stays in sync with the struct.
- `comptime` format strings already: keep them `comptime` through wrappers (`comptime fmt: []const u8, args: anytype`).
- Don't `inline` by reflex; `inline fn` only on tiny hot helpers or when a comptime-known argument must propagate.

## 3. Allocation discipline

- Heap allocation in a hot or periodic path is a bug until measured otherwise. `std.fmt.allocPrint` for a string that is written out immediately: use `writer.print` into the destination, or `std.fmt.bufPrint` into a stack buffer.
- Ownership in the type: a function that allocates takes `gpa: Allocator` and documents who frees; `errdefer gpa.free(x)` right after every allocation that is returned.
- Per-request / per-tick work: one `ArenaAllocator`, `arena.reset(.retain_capacity)` each round, never free individual items.
- `ArrayList`: `try list.ensureUnusedCapacity(gpa, n)` then `appendAssumeCapacity` in the loop. `initCapacity` when the size is known.
- Fixed upper bound? `[N]T` + len (`std.BoundedArray` is gone), or `std.heap.FixedBufferAllocator` on a stack buffer.
- Choosing (langref "Choosing an Allocator"): library → take an `Allocator` parameter, never pick one; bound known at comptime → `FixedBufferAllocator`; run-to-completion CLI → one `ArenaAllocator`, never free; cyclic work (frame, request, tick) → arena per cycle; linking libc → `std.heap.c_allocator` is the langref's pick; otherwise `std.heap.DebugAllocator` in debug and `std.heap.smp_allocator` in release. Set it up once in `main` and pass it down. `page_allocator` only as an arena's backing.
- Many same-size objects created and destroyed → `std.heap.MemoryPool(T)` instead of the general allocator.
- Building a string of unknown size → `std.Io.Writer.Allocating` and print into its `.writer`; take the result once, instead of chained `allocPrint`s.
- Document ownership in the doc comment ("caller owns the returned memory"). Slices into an `ArrayList` die on the next resize: say so or copy.
- `std.process.Init` gives `gpa`, `arena`, `io`, `environ_map`, args: prefer `pub fn main(init: std.process.Init) !void` over building them by hand. Read env from `environ_map`, not `std.c.getenv`.

## 4. Errors are values, not noise

- `catch {}` is allowed only for best-effort cleanup inside `defer` (delete temp file, close). Anywhere else it hides `OutOfMemory` and produces silently wrong state: propagate with `try`, or handle the named error: `catch |err| switch (err) { error.FileNotFound => default, else => |e| return e }`.
- Never `catch unreachable` on I/O or allocation. `unreachable` / `.?` only for invariants the code itself guarantees.
- Narrow error sets on public APIs (`error{Invalid, TooLong}!T`) so callers can switch exhaustively; `anyerror` only at the top.
- `errdefer` for every acquired resource in a function that can fail after acquiring it.
- Log once at the boundary that decides to drop the error, with `@errorName(err)`; don't log-and-rethrow.

## 5. Types that carry meaning

- `enum(u8)` / `enum(u32)` with `_` (non-exhaustive) for wire and C values instead of bare ints; `@enumFromInt` at the boundary only.
- `packed struct(u32)` for flag words instead of `& 0x4` masks.
- Tagged `union(enum)` for state machines; labeled `switch` with `continue :label next_state` for parsers/state loops (no `while (true)` + state var).
- `?T` instead of sentinel values (-1, 0, empty string) in Zig code; convert at the C boundary.
- Distinct ids: `enum(u32) { _ }` so a window id cannot be passed as a workspace id.
- Sentinel slices `[:0]const u8` where a C call needs NUL, so the type proves it; `[*c]` only in extern signatures, converted immediately.

## 6. Data-oriented layout for hot data

- Many records iterated by one field: `std.MultiArrayList(T)` (struct of arrays), not `ArrayList(T)`.
- Order struct fields largest alignment first or let Zig reorder (non-`extern` structs); check `@sizeOf` in a test when size matters.
- Indexes (`u32`) instead of pointers into growable lists: pointers dangle on resize, indexes don't and are half the size.
- String interning: store `[]const u8` once in an arena, compare ids.
- Hash maps: `std.array_hash_map` when you also iterate; `getOrPut` instead of `get` then `put` (one hash, not two).

## 7. Speed where it is measured

- Byte scanning: `std.mem.findScalar` / `find` / `findAny` are already vectorized; hand-roll `@Vector` only when a bench beats them (like `providers/files/index.zig` `Lanes`).
- `@Vector(N, T)` + `@splat`, `@select`, `@reduce`; size N from `std.simd.suggestVectorLength(T) orelse 16`, not a hard-coded 32 if the target may lack AVX2.
- `@branchHint(.cold)` on error/slow paths inside hot loops; `.likely`/`.unlikely` only after profiling.
- `@memcpy` / `@memset` / `@memmove` (overlap) instead of byte loops or deprecated `mem.copyForwards`.
- Wrapping/saturating ops (`+%`, `+|`) only where wrap is intended; they document intent and remove a safety check.
- Build mode per binary: `ReleaseSafe` for anything parsing untrusted input (IPC, files, network); `ReleaseFast` is acceptable for pure offline tools after their tests pass in `ReleaseSafe`. In ReleaseSafe hot loops, `@setRuntimeSafety(false)` scoped to the loop only after a bench and with bounds proven above it.
- Measure: `nix run .#bench`, `perf record`, `valgrind --tool=massif` for allocations. No optimization lands without a number.

## 8. C boundary

- `@cImport` is deprecated: keep hand-written `extern fn` declarations (small, explicit) or `b.addTranslateC`. Never mix both for one header.
- Wrap each C call once in a Zig function that converts: `c_int` result to an error set, `[*c]` to slices, NUL strings to `[:0]`, nullable pointers to `?*T`. Callers never see C types.
- Move logic out of C when it doesn't need a C-only library; keep C files thin glue over the library.
- `extern struct` only for structs shared with C; everything else is a normal struct so Zig can reorder.

## 9. API hygiene (0.17)

- Section 0 table is the deprecation list; the audit flags the common ones.
- Writers: take `*std.Io.Writer`, implement `format(self, w: *std.Io.Writer)` and print with `{f}`; no `allocPrint` to build text that goes to a writer.
- Pass `io: std.Io` explicitly; never a hidden global Io except in tests (`std.testing.io`).
- `zig fmt` clean, no `usingnamespace`, no `anytype` where a concrete type or `comptime T` works.

## 10. Tests that find bugs

- `test` blocks next to the code. `std.testing.allocator` fails the test on any leak.
- Code that allocates: `try std.testing.checkAllAllocationFailures(std.testing.allocator, testFn, .{args})` reruns the test failing each allocation in turn, proving every `errdefer` path. `std.testing.FailingAllocator` for one specific failure.
- Parsers and protocol decoders: fuzz with `try std.testing.fuzz(ctx, testOne, .{ .corpus = &.{...} })`, where `testOne(ctx, smith: *std.testing.Smith) anyerror!void` draws inputs from `smith`; run with `zig build test --fuzz` (`-ffuzz`). The same test runs once on the corpus in normal runs.
- `std.testing.expectEqual(expected, actual)`: expected comes first. `expectEqualSlices` / `expectEqualStrings` print a diff.
- I/O in tests through `std.testing.io`.

## 11. Style (langref "Style Guide")

- `camelCase` functions, `TitleCase` types (and functions returning a type), `snake_case` variables, fields and constants. A struct with no fields that is never instantiated is a namespace: `snake_case`. A file with top-level fields is a type: `TitleCase.zig`.
- Acronyms are words: `XmlParser`, `readU32Be`, not `XMLParser`.
- Don't repeat the namespace: `json.Value`, not `json.JsonValue`. No `Value`, `Data`, `Context`, `Manager`, `State`, `utils`, `misc` in type names: they say nothing.
- No `_private` underscore prefixes: Zig has no private fields; name by meaning and document invariants. Keyword clash → `@"type"`.
- Short names in small scopes, longer names at wider scopes.
- Doc comments (`///`, `//!`) skip what the name already says. Write "assume" for invariants that are unchecked Illegal Behavior when broken and "assert" for safety-checked ones. Repeating docs across similar functions is fine.
- Lists longer than two items: one per line with a trailing comma so `zig fmt` keeps it vertical. Aim for 100 columns.

## Review flow

1. `scripts/audit.sh` and note counts.
2. Read the hot path end to end before touching it (perf.md budgets).
3. Fix in this priority: correctness (errors swallowed, races) → concurrency config → allocations in hot paths → comptime dispatch → deprecated APIs.
4. `nix run .#build -- daemon`, `nix run .#test -- //daemon:daemon-tests`, `nix run .#bench` for perf changes. Rerun the audit; counts only go down.
