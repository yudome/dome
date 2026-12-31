BUILDS=$CACHE/builds
HISTORY=$CACHE/history

size() {
	awk -v n="$1" 'BEGIN { if (n >= 1e8) printf "%.1f GB\n", n / 1e9; else printf "%.0f MB\n", n / 1e6 }'
}

used_by() {
	{ du -sxB1 "$1" 2>/dev/null || true; } | awk '{ n = $1 } END { printf "%d\n", n }'
}

active() {
	local file
	for file in "$BUILDS"/*; do
		[[ ${file##*/} =~ ^[0-9]+$ ]] || continue
		if kill -0 "${file##*/}" 2>/dev/null; then jq -c . "$file" 2>/dev/null || true; else rm -f "$file"; fi
	done
}

running() {
	{ find "$SERVICE/work" -mindepth 1 -maxdepth 1 2>/dev/null || true; } | wc -l
}

processes() {
	local pids
	if [ -d "$GROUP" ]; then
		pids=$(find "$GROUP" -name cgroup.procs -exec cat {} + 2>/dev/null || true)
	else
		pids=$(pgrep -U "$UID" -f 'nativelink|buck2|rustc|zig' || true)
	fi
	[ -z "$pids" ] || ps -o pid=,rss=,time=,args= -p "${pids//$'\n'/,}" || true
}

workers() {
	local rows
	rows=$(processes)
	[ "$rows" ] || {
		echo 'nothing is running'
		return
	}
	sort -k2,2nr <<<"$rows" | awk '{
		n = $2 * 1024; pid = $1; used = $3
		$1 = $2 = $3 = ""; sub(/^ +/, "")
		printf "%8s %9s %9s  %s\n", pid, n >= 1e8 ? sprintf("%.1f GB", n / 1e9) : sprintf("%.0f MB", n / 1e6), used, substr($0, 1, 110)
	}'
}

resources() {
	local rows linkers waiting=0 place count before after
	echo "budget     ${SETTINGS[cpus]} CPUs, $(size $(($(budget_kb) * 1024))) of $(size "$(memory_total)") for compilers"
	if [ -d "$GROUP" ]; then
		shown() {
			local value
			value=$(<"$GROUP/$1")
			if [ "$value" = max ]; then echo 'no limit'; else size "$value"; fi
		}
		before=$(awk '{ print $2; exit }' "$GROUP/cpu.stat")
		sleep 0.25
		after=$(awk '{ print $2; exit }' "$GROUP/cpu.stat")
		echo "memory     $(shown memory.current) now, $(shown memory.peak) peak, $(shown memory.high) soft, $(shown memory.max) hard"
		echo "swap       $(shown memory.swap.current) now, $(shown memory.swap.max) hard"
		awk -v n=$((after - before)) 'BEGIN { printf "cpu        %.1f CPUs in use\n", n / 250000 }'
	fi
	rows=$(processes)
	linkers=$(grep -cE 'ld\.lld|/ld ' <<<"$rows" || true)
	while read -r place; do
		count=$(cd "$place" && "$BUCK2" status --snapshot 2>/dev/null |
			jq '.snapshot // {} | [0, (.re_executes_started // 0) - (.re_executes_finished_successfully // 0) - (.re_executes_finished_with_error // 0)] | max' 2>/dev/null || true)
		waiting=$((waiting + ${count:-0}))
	done < <(active | jq -r .workspace | sort -u)
	count=$(running)
	waiting=$((waiting > count ? waiting - count : 0))
	echo "actions    $count running, $waiting waiting, $linkers linking"
}

status() {
	local builds
	if alive; then echo "service    running on $ADDRESS"; else echo 'service    stopped, starts with the next build'; fi
	builds=$(active)
	echo "builds     $(grep -c . <<<"$builds" || true) active"
	jq -r '"           \(now - .started | round) s  \(.workspace)  \(.command | join(" ") | .[:90])"' <<<"$builds"
	resources
}

profile_report() {
	local verb trace=$ROOT/buck-out/profile.json code=0
	cd "$ROOT"
	for verb in summary slowest-path critical-path; do
		printf '\n%s\n' $verb
		"$BUCK2" log $verb || true
	done
	"$BUCK2" log chrome-trace --trace-path "$trace" || code=$?
	printf '\ntrace: %s\n' "$trace"
	return $code
}

stats() {
	local name found total=0 place places=()
	for name in service zig rustc downloads toolchains; do
		found=$(used_by "$CACHE/$name")
		total=$((total + found))
		printf '%-12s %9s\n' $name "$(size "$found")"
	done
	printf '%-12s %9s  budget %s GB\n' total "$(size $total)" "${SETTINGS[disk_gb]}"
	while read -r place; do
		[ ! -f "$place/.buckconfig" ] || places+=("$place")
	done < <(tail -n 20 "$HISTORY" 2>/dev/null | jq -r .workspace | sort -u)
	for place in "${places[@]}"; do
		(cd "$place" && "$BUCK2" log what-ran --format json 2>/dev/null) || true
	done | { grep '^{' || true; } | jq -nr --arg places ${#places[@]} '
		reduce inputs.reproducer as $how ({run: 0, reused: 0, joined: 0, seen: {}};
			$how.details.digest as $digest
			| if $how.executor // "" | ascii_downcase | contains("cache") then .reused += 1
			  elif $digest and .seen[$digest] then .joined += 1
			  else .run += 1 | if $digest then .seen[$digest] = true else . end end)
		| (.run + .reused + .joined) as $asked | select($asked > 0)
		| "last builds of \($places) workspaces: \($asked) actions, \(.run) run, \(.reused) from the cache, \(.joined) joined to one already running",
		  "hit rate \(100 * (.reused + .joined) / $asked | floor) %"'
}
