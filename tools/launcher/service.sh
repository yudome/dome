SERVICE=$CACHE/service
KEYS=$CACHE/keys
PORT=${DOME_BUILD_PORT:-$((47000 + UID % 1000 * 2))}
ADDRESS=grpc://localhost:$PORT
UNIT=dome-build-service-$PORT
GROUP=/sys/fs/cgroup/user.slice/user-$UID.slice/user@$UID.service/dome.slice/$SLICE

systemd() {
	[ -z "$MAC" ] && [ -e "${XDG_RUNTIME_DIR:-}/systemd/private" ]
}

alive() {
	{ : <>"/dev/tcp/127.0.0.1/$PORT"; } 2>/dev/null
}

busy() {
	[ -n "$(ls -A "$SERVICE/work" 2>/dev/null)" ]
}

budget_kb() {
	echo $(($(memory_total) * SETTINGS[memory_percent] / 100 / 1024))
}

make_keys() (
	[ ! -f "$KEYS/client.pem" ] || return 0
	fresh=$KEYS.$$
	umask 077
	rm -rf "$fresh"
	mkdir -p "$fresh"
	cd "$fresh"
	new=(openssl req -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -pkeyopt ec_param_enc:named_curve -nodes)
	printf '%s\n' '[req]' distinguished_name=name x509_extensions=ca prompt=no '[name]' 'CN=dome build' '[ca]' \
		basicConstraints=critical,CA:TRUE keyUsage=critical,keyCertSign,cRLSign subjectKeyIdentifier=hash >ca.conf
	"${new[@]}" -x509 -config ca.conf -days 3650 -keyout ca.key -out ca.crt
	for name in server client; do
		printf '%s\n' '[req]' distinguished_name=name prompt=no '[name]' "CN=dome $name" >$name.conf
		printf '%s\n' basicConstraints=CA:FALSE keyUsage=critical,digitalSignature "extendedKeyUsage=${name}Auth" \
			subjectAltName=DNS:localhost,IP:127.0.0.1 >$name.ext
		"${new[@]}" -config $name.conf -keyout $name.key -out $name.csr
		openssl x509 -req -sha256 -in $name.csr -CA ca.crt -CAkey ca.key -CAcreateserial -days 3650 -extfile $name.ext -out $name.crt
	done
	cat client.crt client.key >client.pem
	rm ca.key
	rm -rf "$KEYS"
	mv "$fresh" "$KEYS"
)

service_config() {
	local text disk=$((SETTINGS[disk_gb] * GB))
	text=$(<"$NATIVELINK_CONFIG")
	text=${text//@service@/"$SERVICE"}
	text=${text//@keys@/"$KEYS"}
	text=${text//@port@/"$PORT"}
	text=${text//@worker_port@/"$((PORT + 1))"}
	text=${text//@cpus@/"${SETTINGS[cpus]}"}
	text=${text//@memory_kb@/"$(budget_kb)"}
	text=${text//@libraries@/"${LD_LIBRARY_PATH:-}"}
	text=${text//\"@cas_bytes@\"/$((disk * 3 / 4))}
	echo "$text"
}

recently_used() {
	[ -n "$(find "$SERVICE/used" -mmin "-${SETTINGS[idle_minutes]}" 2>/dev/null)" ]
}

in_use() {
	local file
	busy && return
	for file in "$CACHE/builds"/*; do
		kill -0 "${file##*/}" 2>/dev/null && return
	done
	return 1
}

serve() {
	local child jobs
	mkdir -p "$SERVICE"
	make_keys
	replace "$SERVICE/config.json5" "$(service_config)"
	touch "$SERVICE/used"
	echo $$ >"$SERVICE/pid"
	RUST_LOG=${DOME_BUILD_LOG:-warn} MIMALLOC_PURGE_DELAY=0 "$NATIVELINK" "$SERVICE/config.json5" &
	child=$!
	finish() {
		mapfile -t jobs < <(jobs -p)
		kill -TERM "${jobs[@]}" 2>/dev/null || true
		for _ in {1..100}; do
			kill -0 $child 2>/dev/null || return 0
			sleep 0.1
		done
		kill -KILL $child 2>/dev/null || true
	}
	trap 'finish; exit 0' TERM INT HUP
	rm -rf "$SERVICE/closing"
	while kill -0 $child 2>/dev/null; do
		sleep 20 &
		wait $! || true
		! in_use || touch "$SERVICE/used"
		! recently_used || continue
		mkdir "$SERVICE/closing"
		sleep 1
		if ! recently_used; then
			finish
			gc
			rm -rf "$SERVICE/closing"
			exit 0
		fi
		rmdir "$SERVICE/closing"
	done
	wait $child
}

limit_slice() {
	systemctl --user set-property --runtime "$SLICE" \
		"MemoryHigh=${SETTINGS[slice_memory_high]}" "MemoryMax=${SETTINGS[slice_memory_max]}" "MemorySwapMax=${SETTINGS[slice_swap_max]}" \
		"CPUWeight=${SETTINGS[slice_cpu_weight]}" "IOWeight=${SETTINGS[slice_io_weight]}" "TasksMax=$SLICE_TASKS"
}

launch() {
	local name kept=()
	: >"$SERVICE/log"
	if systemd; then
		limit_slice
		systemctl --user reset-failed "$UNIT" 2>/dev/null || true
		for name in HOME XDG_CACHE_HOME XDG_CONFIG_HOME "${!DOME_BUILD_@}"; do
			[ -z "${!name:-}" ] || kept+=("--setenv=$name=${!name}")
		done
		systemd-run --user --quiet --collect --unit="$UNIT" --slice="$SLICE" "${UNIT_PROPERTIES[@]}" \
			--property=StandardOutput="append:$SERVICE/log" --property=StandardError="append:$SERVICE/log" "${kept[@]}" "$DOME_LAUNCHER" daemon serve
	else
		(
			set -m
			nice -n 5 "$DOME_LAUNCHER" daemon serve </dev/null >"$SERVICE/log" 2>&1 9>&- &
		)
	fi
}

start_service() {
	PROBLEM=
	mkdir -p "$SERVICE"
	touch "$SERVICE/used"
	if alive && [ ! -d "$SERVICE/closing" ]; then
		[ -f "$KEYS/client.pem" ] || PROBLEM="port $PORT is already in use by another service"
		return 0
	fi
	exec 9>"$CACHE/service.lock"
	flock 9
	for _ in {1..200}; do
		if [ ! -d "$SERVICE/closing" ] || ! alive; then break; fi
		sleep 0.05
	done
	if ! alive; then
		PROBLEM="the build service did not start, see $SERVICE/log"
		if launch; then
			for _ in {1..200}; do
				! alive || {
					PROBLEM=
					break
				}
				sleep 0.05
			done
		fi
	fi
	exec 9>&-
}

stop_service() {
	local keeper
	keeper=$(cat "$SERVICE/pid" 2>/dev/null || true)
	if systemd; then
		systemctl --user stop "$UNIT" 2>/dev/null || true
	elif [ "$keeper" ] && [[ $(ps -o args= -p "$keeper") = *'daemon serve'* ]]; then
		kill -TERM "$keeper"
	fi
	for _ in {1..300}; do
		! alive && { systemd || ! kill -0 "$keeper" 2>/dev/null; } && return
		sleep 0.05
	done
	return 1
}
