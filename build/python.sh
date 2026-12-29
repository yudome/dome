shim=$1 deps=$2 filter=$3 action=$4
shift 4
script=$1
shift
case "$script" in
    */rustc_action.py)
        PYTHONPATH=${shim%/*}
        export PYTHONPATH
        exec python3 -S "$action" "$script" "$@"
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
        exec python3 -S "$deps" "$@"
        ;;
    */failure_filter_action.py)
        exec python3 -S "$filter" "$@"
        ;;
    *)
        exec python3 -S "$script" "$@"
        ;;
esac
