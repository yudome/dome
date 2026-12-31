LUPA=(//daemon/agent/crates/agentd:agentd //daemon/agent/crates/lupa:lupa-bin //daemon/agent/crates/voice:dome-speech //daemon/agent/crates/remote:dome-remote)
EVERYTHING=(//daemon/agent/... //apps/... //assets/... //daemon/... //desktop/... //tools/...)
LOST='without shared results, without joining identical work, and without the common memory budget'

usage() {
	cat <<'END'
usage: nix run . -- COMMAND

  build [NAME...]    daemon, shell and lupa when no name is given
  test [NAME...]     every test when no name is given
      --release  --changed  --affected  --since REV  --jobs N  --low-memory
      --priority low|high  --standalone
  install [PIECE]    run NAME [ARGS]    sim dome    lint    bench    doctor
  release [--minor|--major|--version X.Y.Z] [--name TEXT] [--notes TEXT] [--draft]
  notes VERSION [--auto]
  watch [NAME...]    profile [NAME...]
  status    workers    resources
  cache stats|verify|gc|clean
  clean [--workspace]
  daemon status|stop|restart
  buck2 ARGS         anything else also goes to buck2 as it is
END
}

read_options() {
	local arg name value inline
	NAMES=() FLAGS=() AFTER=() STANDALONE='' CHANGED='' RELEASE='' JOBS='' SINCE=''
	while [ $# != 0 ]; do
		arg=$1 name=${1%%=*} inline=''
		shift
		case $name in
			--since | --jobs | -j | --priority | -c | --config | --target-platforms | -v | --verbose | --console | --event-log | --build-report | --exclude-targets)
				if [ "$name" != "$arg" ]; then
					value=${arg#*=} inline=1
				else
					[ $# != 0 ] || die "$name needs a value"
					value=$1
					shift
				fi
				;;
		esac
		case $name in
			--)
				AFTER=("$@")
				return
				;;
			--release) RELEASE=1 ;;
			--changed | --affected) CHANGED=1 ;;
			--since) CHANGED=1 SINCE=$value ;;
			--standalone) STANDALONE=1 ;;
			--low-memory) JOBS=1 ;;
			--jobs | -j)
				[[ $value =~ ^0*[1-9][0-9]*$ ]] || die "--jobs must be a whole number above zero, not '$value'"
				JOBS=$((10#$value))
				;;
			--priority)
				case $value in
					low | high) FLAGS+=(-c "dome.priority=$value") ;;
					normal) ;;
					*) die "--priority must be low, normal or high, not '$value'" ;;
				esac
				;;
			-c | --config | --target-platforms | -v | --verbose | --console | --event-log | --build-report | --exclude-targets)
				if [ "$inline" ]; then FLAGS+=("$arg"); else FLAGS+=("$arg" "$value"); fi
				;;
			-*) FLAGS+=("$arg") ;;
			*) NAMES+=("$arg") ;;
		esac
	done
}

targets() {
	local name
	CHOSEN=()
	for name; do
		case $name in
			shell) CHOSEN+=(//:dome) ;;
			lupa) CHOSEN+=("${LUPA[@]}") ;;
			-* | *:* | */* | *...) CHOSEN+=("$name") ;;
			*) CHOSEN+=("//:$name") ;;
		esac
	done
}

prepare() {
	SHARED=''
	if [ -e "$ROOT/target/execroot" ] || [ -L "$ROOT/cache" ]; then
		die "this checkout still holds Bazel's output, which buck2 cannot watch; run: chmod -R u+w target; rm -rf target cache"
	fi
	if [ -z "$STANDALONE" ]; then
		start_service
		if [ "$PROBLEM" ]; then echo "dome: $PROBLEM; building alone, $LOST" >&2; else SHARED=1; fi
	fi
	configure "${SHARED:+$ADDRESS}"
}

in_slice() {
	SLICED=()
	systemd || return 0
	! exists "$GROUP"/dome-build-daemon*.scope || return 0
	limit_slice
	SLICED=(systemd-run --user --scope --quiet --collect --slice="$SLICE" --unit="dome-build-daemon-$$" --property=OOMPolicy=continue --)
}

anchor() {
	local place=$CACHE/anchor info=$HOME/.buck/buckd$CACHE/anchor/v2/buckd.info
	! kill -0 "$(jq -r .pid "$info" 2>/dev/null)" 2>/dev/null || return 0
	(
		flock 9
		mkdir -p "$place"
		replace "$place/.buckconfig" "$(<"$ROOT/.buckconfig")"
		replace "$place/.buckconfig.local" "$(<"$ROOT/.buckconfig.local")"
		cd "$place"
		in_slice
		"${SLICED[@]}" "$BUCK2" server >/dev/null 2>&1 9>&- || true
	) 9>"$CACHE/anchor.lock"
}

buck() {
	local child='' code=0 interrupt
	[ -z "$SHARED" ] || [ "$MAC" ] || anchor
	mkdir -p "$BUILDS"
	jq -nc --arg workspace "$ROOT" '{$workspace, command: $ARGS.positional, started: now}' --args -- "$@" >"$SCRATCH/record"
	mv "$SCRATCH/record" "$BUILDS/$$"
	in_slice
	interrupt=$(trap -p INT)
	trap '' INT
	trap '[ -z "$child" ] || kill -TERM "$child" 2>/dev/null' TERM
	cd "$ROOT"
	env --default-signal=INT "${SLICED[@]}" "$BUCK2" "$@" <&0 &
	child=$!
	while :; do
		code=0
		wait "$child" || code=$?
		kill -0 "$child" 2>/dev/null || break
	done
	trap - INT TERM
	eval "$interrupt"
	rm -f "${BUILDS:?}/$$"
	[ -z "$SHARED" ] || touch "$SERVICE/used"
	return $code
}

threads() {
	local most=$(($(memory_total) * SETTINGS[memory_percent] / 100 / 1500000000))
	most=$((most < SETTINGS[cpus] ? most : SETTINGS[cpus]))
	echo $((most > 1 ? most : 1))
}

edited() {
	local code=0
	[ -e "$ROOT/buck-out/bin" ] && [ -e "$ROOT/.git" ] || return
	git -C "$ROOT" diff --quiet HEAD || code=$?
	[ $code = 1 ]
}

call() {
	local flags=("${FLAGS[@]}") verb=$1
	shift
	[ -z "$RELEASE" ] || flags+=(--target-platforms //build/platforms:release)
	[ -z "$CHANGED" ] || flags+=(--skip-incompatible-targets)
	[ -z "$JOBS" ] || flags+=(--local-only -c dome.local=on -j "$JOBS")
	flags+=("${PRIVATE[@]}")
	[ "$SHARED" ] || [ "$JOBS" ] || flags+=(-j "$(threads)")
	CODE=0
	if [ "$verb" = build ]; then
		buck build "${flags[@]}" "$@" >"$SCRATCH/built" || CODE=$?
	else
		buck "$verb" "${flags[@]}" "$@" || CODE=$?
	fi
}

attempt() {
	local changed=$ROOT/buck-out/changed
	prepare
	PRIVATE=()
	[ -z "$MAC" ] || ! edited || PRIVATE=(--setting action_cache.default_allow_upload=false)
	for _ in 1 2 3; do
		rm -f "$changed"
		call "$@"
		[ -e "$changed" ] || break
		echo 'dome: a source file changed during the build; building again' >&2
	done
	if [ "$CODE" != 0 ] && [ "$SHARED" ] && ! alive; then
		echo "dome: the build service stopped; building alone, $LOST" >&2
		configure ''
		SHARED=''
		call "$@"
	elif [ "$CODE" = 2 ] && [ "$SHARED" ]; then
		echo 'dome: a build tool failed, not the code; trying once more from a fresh state' >&2
		(cd "$ROOT" && "$BUCK2" kill >/dev/null 2>&1) || true
		call "$@"
	fi
	jq -nc --arg workspace "$ROOT" --arg command "$1" --argjson code "$CODE" '{$workspace, $command, ended: now, $code}' >>"$HISTORY"
}

swap() {
	[ ! "$1" -ef "$3" ] || return 0
	mkdir -p "${1%/*}"
	ln -s "$2" "$1.$$"
	mv -fT "$1.$$" "$1"
}

publish() {
	local path package target name link up ready=''
	declare -gA PROGRAMS=()
	! host_ready || ready=1
	mkdir -p "$ROOT/buck-out/bin"
	swap "$ROOT/target/bin" ../buck-out/bin "$ROOT/buck-out/bin"
	while IFS='|' read -r path package target; do
		name=${path##*/}
		[ "$name" != "${target//-/_}" ] || name=$target
		case $package:$target in
			desktop/shell:shell) name=dome-shell ;;
			daemon/agent/crates/lupa:lupa-bin) name=lupa ;;
		esac
		link=$ROOT/buck-out/bin/${package:+$package/}$name
		up=${package:+$package/}
		up=../${up//+([!\/])\//../}
		PROGRAMS[$path]=$path
		[ -z "$ready" ] || ! fit "$ROOT/$path" "$ROOT/buck-out/fit/$path" || PROGRAMS[$path]=buck-out/fit/$path
		swap "$link" "$up${PROGRAMS[$path]#buck-out/}" "$ROOT/${PROGRAMS[$path]}"
	done < <(jq -r '.[] | split("\n")[] | . as $path
		| capture("/root/[0-9a-f]+/(?:(?<package>.+)/)?__(?<target>[^/]+)__/")
		| "\($path)|\(.package // "")|\(.target)"' "$SCRATCH/built")
}

choose() {
	local default=("$@")
	if [ "$CHANGED" ]; then
		prepare
		[ "${default[0]}" != //:daemon ] || default=("${EVERYTHING[@]}")
		affected "$SINCE" "${default[@]}"
		[ ${#CHOSEN[@]} != 0 ] || echo 'dome: nothing affected'
	else
		targets "${NAMES[@]}"
		[ ${#CHOSEN[@]} != 0 ] || CHOSEN=("$@")
	fi
}

build() {
	read_options "$@"
	choose //:daemon //:dome "${LUPA[@]}"
	[ ${#CHOSEN[@]} != 0 ] || return 0
	attempt build --show-json-output "${CHOSEN[@]}"
	[ "$CODE" != 0 ] || publish
	return "$CODE"
}

test_targets() {
	read_options "$@"
	choose "${EVERYTHING[@]}"
	[ ${#CHOSEN[@]} != 0 ] || return 0
	[ ${#AFTER[@]} = 0 ] || CHOSEN+=(-- "${AFTER[@]}")
	attempt test "${CHOSEN[@]}"
	return "$CODE"
}

leave() {
	cleanup
	trap - EXIT
	exec "$@"
}

script() {
	local name=$1
	shift
	[ "${1:-}" != -- ] || shift
	leave bash "$ROOT/tools/$name.sh" "$@"
}

run() {
	local name=${1:-} program
	[ "$name" ] || die 'run what?'
	shift
	case $name in
		bench | blame | dead-code | desktop-gate | doctor | icons | link | lint | plugin) script "$name" "$@" ;;
		vm)
			[ "${1:-}" != -- ] || shift
			if [ $# = 0 ]; then
				echo 'usage: nix run .#vm -- images|ensure|overlay|snapshot|restore|backup|list|bench [tag] (running VMs: yudae vm)'
				echo 'missing vm verb' >&2
				exit 1
			fi
			cd "$ROOT"
			outside_slice "$ROOT/vm/images" "$@"
			return
			;;
	esac
	read_options "$name" "$@"
	targets "${NAMES[0]}"
	attempt build --show-json-output "${CHOSEN[@]}"
	[ "$CODE" = 0 ] || return "$CODE"
	publish
	program=$(jq -r '.[]' "$SCRATCH/built")
	leave "$ROOT/${PROGRAMS[$program]:-$program}" "${NAMES[@]:1}" "${AFTER[@]}"
}

watch() {
	local seen='' now started code
	trap 'exit 0' INT
	while :; do
		now=$(fingerprint)
		if [ "$now" != "$seen" ]; then
			seen=$now started=${EPOCHREALTIME/[.,]/} code=0
			build "$@" || code=$?
			[ $code != 143 ] || exit $code
			started=$(((${EPOCHREALTIME/[.,]/} - started) / 100000))
			echo "dome: $([ $code = 0 ] && echo built || echo failed) in $((started / 10)).$((started % 10)) s, waiting for changes"
		fi
		sleep 1
	done
}

daemon() {
	local code=0
	[ -z "$ROOT" ] || cd "$ROOT"
	case ${1:-} in
		serve) serve ;;
		status) "$BUCK2" status 2>&1 ;;
		stop | restart)
			"$BUCK2" kill || code=$?
			[ $code = 0 ] && [ "$1" = restart ] || return $code
			prepare
			buck server
			;;
		*) die 'usage: nix run .#daemon -- status|stop|restart' ;;
	esac
}

cleanup() {
	rm -rf "${SCRATCH:?}"
	rm -f "${BUILDS:?}/$$"
}

main() {
	local name=${1:-help} arg raw=()
	case $name in help | -h | --help)
		usage
		return
		;;
	esac
	load_settings
	mkdir -p "$BUILDS"
	SCRATCH=$(mktemp -d)
	STANDALONE=''
	trap cleanup EXIT
	case $name in
		build | release | notes | watch | cache | status | workers | resources | run | daemon)
			shift
			"$name" "$@"
			;;
		test)
			shift
			test_targets "$@"
			;;
		profile)
			shift
			build "$@"
			profile_report
			;;
		lint | bench | doctor) script "$@" ;;
		install)
			shift
			script install "$@"
			;;
		sim)
			[ "${2:-}" = dome ] || die 'usage: nix run .#sim -- dome [ARGS]'
			script sim "${@:3}"
			;;
		clean)
			case "${*:2}" in '' | --workspace) ;; *) die 'usage: nix run .#clean -- [--workspace]; the shared cache is nix run .#cache -- clean' ;; esac
			cd "$ROOT"
			"$BUCK2" clean
			;;
		*)
			[ "$name" != buck2 ] || shift
			for arg; do
				if [ "$arg" = --standalone ]; then STANDALONE=1; else raw+=("$arg"); fi
			done
			prepare
			buck "${raw[@]}"
			;;
	esac
}
