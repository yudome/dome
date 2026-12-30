python=$1 shim=$2 deps=$3 filter=$4 action=$5
shift 5
script=$1
shift
case "$script" in
    */rustc_action.py)
        PYTHONPATH=${shim%/*}
        export PYTHONPATH
        exec "$python" -S "$action" "$script" "$@"
        ;;
    */transitive_dependency_symlinks.py)
        out=
        artifacts=
        for arg in "$@"; do
            case "$arg" in
                --out-dir=*) out=${arg#--out-dir=} ;;
                --artifacts=*) artifacts=${arg#--artifacts=} ;;
            esac
        done
        if [ -n "$out" ] && [ -n "$artifacts" ]; then
            empty=1
            while IFS= read -r line; do
                case "$line" in
                    *'['*) case "$line" in *'[]'*) ;; *) empty= ;; esac ;;
                esac
            done < "$artifacts"
            if [ -n "$empty" ]; then
                mkdir -p "$out"
                exit 0
            fi
        fi
        exec "$python" -S "$deps" "$@"
        ;;
    */failure_filter_action.py)
        exec "$python" -S "$filter" "$@"
        ;;
    *)
        exec "$python" -S "$script" "$@"
        ;;
esac
